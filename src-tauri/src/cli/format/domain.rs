//! Defensive human-readable text formatters for the domain tools:
//! mail, drafts, tasks, notes, calendar, contacts, and meetings.
//!
//! Field names mirror the wire shapes in `crate::mcp::schema` and
//! `crate::mcp::tools::{contacts,meetings,notes}` (`camelCase`).
//! Every formatter returns `None` on an unexpected shape so the
//! caller in [`super::render_tool_text`] falls back to generic
//! pretty JSON instead of panicking on outside data. Truncation is
//! char-safe (counted in `char`s, never byte-indexed), and `--json` /
//! `--compact` output is untouched: it never reaches these helpers.

use serde_json::Value;

use super::{first_line_summary, truncate, value_array, value_bool, value_i64, value_str};

/// Non-empty trimmed string field, if present.
fn field_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value_str(value, key).filter(|text| !text.trim().is_empty())
}

/// String items of an array field (non-string entries are dropped).
fn str_array(value: &Value, key: &str) -> Vec<String> {
    match value_array(value, key) {
        Some(items) => items
            .iter()
            .filter_map(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    }
}

/// Display form of a numeric (or stringified numeric) field.
fn num_display(value: &Value, key: &str) -> Option<String> {
    let raw = value.get(key)?;
    if let Some(text) = raw.as_str() {
        let text = text.trim();
        if text.is_empty() {
            None
        } else {
            Some(text.to_string())
        }
    } else if let Some(number) = raw.as_i64() {
        Some(number.to_string())
    } else if let Some(number) = raw.as_u64() {
        Some(number.to_string())
    } else if let Some(number) = raw.as_f64() {
        if number.is_finite() {
            Some(number.to_string())
        } else {
            None
        }
    } else {
        None
    }
}

/// Integer field, accepting a numeric string form defensively.
fn num_i64(value: &Value, key: &str) -> Option<i64> {
    value_i64(value, key).or_else(|| num_display(value, key)?.parse::<i64>().ok())
}

/// `2026-01-02T15:04:05Z` -> `2026-01-02 15:04`; anything else is
/// returned trimmed (date-only values pass through unchanged).
fn compact_datetime(raw: &str) -> String {
    let raw = raw.trim();
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() >= 16 && chars.get(10) == Some(&'T') {
        let date: String = chars.iter().take(10).collect();
        let time: String = chars.iter().skip(11).take(5).collect();
        format!("{date} {time}")
    } else if let Some((date, time)) = raw.split_once('T') {
        let time: String = time.chars().take(5).collect();
        if date.is_empty() || time.is_empty() {
            raw.to_string()
        } else {
            format!("{date} {time}")
        }
    } else if let Some((date, time)) = raw.split_once(' ') {
        let time: String = time.chars().take(5).collect();
        if date.is_empty() || time.is_empty() {
            raw.to_string()
        } else {
            format!("{date} {time}")
        }
    } else {
        raw.to_string()
    }
}

/// Date part of a timestamp (`2026-01-02`), or the compact form.
fn compact_date(raw: &str) -> String {
    let raw = raw.trim();
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() >= 10 && chars.get(4) == Some(&'-') && chars.get(7) == Some(&'-') {
        chars.iter().take(10).collect()
    } else {
        compact_datetime(raw)
    }
}

/// One-line, char-safe truncated summary of `text`.
fn one_line(text: &str, max_chars: usize) -> String {
    first_line_summary(text, max_chars)
}

/// Pushes the shared `hasMore` hint when the flag is true.
fn push_has_more(lines: &mut Vec<String>, data: &Value, hint: &str) {
    if value_bool(data, "hasMore") == Some(true) {
        lines.push(hint.to_string());
    }
}

/// Joins non-empty `parts` with `sep`, when any survive.
fn join_nonempty(parts: &[&str], sep: &str) -> String {
    parts
        .iter()
        .filter(|part| !part.trim().is_empty())
        .map(|part| part.trim())
        .collect::<Vec<&str>>()
        .join(sep)
}

// ---- shared summary lines ---------------------------------------------------

/// Thread markers: `[U]` unread, `[*]` starred, `[A]` archived.
fn thread_markers(thread: &Value) -> String {
    let mut markers = String::new();
    if value_bool(thread, "unread") == Some(true) {
        markers.push_str("[U]");
    }
    if value_bool(thread, "starred") == Some(true) {
        markers.push_str("[*]");
    }
    if value_bool(thread, "archived") == Some(true) {
        markers.push_str("[A]");
    }
    markers
}

/// Timestamp used for a thread summary line.
fn thread_when(thread: &Value) -> String {
    match field_str(thread, "lastMessageAt").or_else(|| field_str(thread, "lastReceivedAt")) {
        Some(raw) => compact_datetime(raw),
        None => String::new(),
    }
}

/// One thread line: markers, compact date/time, participants,
/// subject, and thread ID. `None` when the entry is not an object
/// carrying at least an id or a subject.
fn thread_line(thread: &Value) -> Option<String> {
    if !thread.is_object() {
        return None;
    }
    let id = field_str(thread, "id").unwrap_or_default();
    let subject_raw = value_str(thread, "subject").unwrap_or_default();
    let subject = if subject_raw.trim().is_empty() {
        "(no subject)".to_string()
    } else {
        one_line(subject_raw, 120)
    };
    if id.is_empty() && subject_raw.trim().is_empty() {
        return None;
    }
    let participants = str_array(thread, "participants");
    let participants = truncate(&participants.join(", "), 80);
    let when = thread_when(thread);
    let markers = thread_markers(thread);
    let mut lead_parts: Vec<String> = Vec::new();
    if !markers.is_empty() {
        lead_parts.push(markers);
    }
    if !when.is_empty() {
        lead_parts.push(when);
    }
    if !participants.is_empty() {
        lead_parts.push(participants);
    }
    let mut line = lead_parts.join(" ");
    if !line.is_empty() {
        line.push(' ');
    }
    line.push_str(&subject);
    let labels = str_array(thread, "labels");
    if !labels.is_empty() {
        line.push_str(&format!(" [{}]", labels.join(", ")));
    }
    if let Some(snoozed) = field_str(thread, "snoozedUntil") {
        line.push_str(&format!(" (snoozed until {})", compact_datetime(snoozed)));
    }
    if !id.is_empty() {
        line.push(' ');
        line.push_str(id);
    }
    Some(line)
}

/// Thread line plus an indented snippet line when one is present.
fn push_thread_lines(lines: &mut Vec<String>, thread: &Value) {
    let Some(line) = thread_line(thread) else {
        return;
    };
    lines.push(line);
    if let Some(snippet) = field_str(thread, "snippet") {
        let snippet = one_line(snippet, 120);
        if !snippet.is_empty() {
            lines.push(format!("  {snippet}"));
        }
    }
}

/// Checkbox marker for a task status.
fn task_marker(status: &str) -> String {
    match status.trim() {
        "open" => "[ ]".to_string(),
        "in_progress" => "[~]".to_string(),
        "completed" => "[x]".to_string(),
        "cancelled" | "canceled" => "[-]".to_string(),
        "" => "[ ]".to_string(),
        other => format!("[{other}]"),
    }
}

/// One task line: marker, title, kind, due value, and task ID.
fn task_line(task: &Value) -> Option<String> {
    if !task.is_object() {
        return None;
    }
    let id = field_str(task, "id").unwrap_or_default();
    let title_raw = value_str(task, "title").unwrap_or_default();
    if id.is_empty() && title_raw.trim().is_empty() {
        return None;
    }
    let title = if title_raw.trim().is_empty() {
        "(untitled task)".to_string()
    } else {
        one_line(title_raw, 120)
    };
    let marker = task_marker(value_str(task, "status").unwrap_or_default());
    let mut line = format!("{marker} {title}");
    if let Some(kind) = field_str(task, "kind") {
        line.push_str(&format!(" ({})", one_line(kind, 40)));
    }
    if let Some(due_value) = field_str(task, "dueValue") {
        let due = if value_str(task, "dueKind") == Some("date") {
            compact_date(due_value)
        } else {
            compact_datetime(due_value)
        };
        line.push_str(&format!(" — due {due}"));
    }
    if !id.is_empty() {
        line.push(' ');
        line.push_str(id);
    }
    Some(line)
}

/// One open-promise line (subject, excerpt, date, ids).
fn promise_line(promise: &Value) -> Option<String> {
    if !promise.is_object() {
        return None;
    }
    let thread = promise.get("thread");
    let subject = field_str(promise, "subject")
        .or_else(|| thread.and_then(|t| field_str(t, "subject")))
        .map(|s| one_line(s, 120));
    let excerpt = field_str(promise, "excerpt").map(|e| one_line(e, 120));
    let sent_at = field_str(promise, "sentAt").map(compact_datetime);
    let thread_id = thread
        .and_then(|t| field_str(t, "id"))
        .or_else(|| field_str(promise, "threadId"))
        .unwrap_or_default();
    let message_id = field_str(promise, "messageId").unwrap_or_default();
    if subject.is_none() && excerpt.is_none() && thread_id.is_empty() {
        return None;
    }
    let mut line = format!(
        "- {}",
        subject.unwrap_or_else(|| "(no subject)".to_string())
    );
    if let Some(excerpt) = excerpt {
        if !excerpt.is_empty() {
            line.push_str(&format!(" — {excerpt}"));
        }
    }
    let mut meta: Vec<String> = Vec::new();
    if let Some(sent_at) = sent_at {
        if !sent_at.is_empty() {
            meta.push(sent_at);
        }
    }
    if !thread_id.is_empty() {
        meta.push(thread_id.to_string());
    }
    if !message_id.is_empty() {
        meta.push(format!("message {message_id}"));
    }
    let recipients = str_array(promise, "recipients");
    if !recipients.is_empty() {
        meta.push(truncate(&recipients.join(", "), 80));
    }
    if !meta.is_empty() {
        line.push_str(&format!(" ({})", meta.join(", ")));
    }
    Some(line)
}

/// Compact when/where label for a calendar event.
fn event_when(event: &Value) -> String {
    let start = field_str(event, "start").unwrap_or_default();
    if value_bool(event, "allDay") == Some(true) {
        return format!("{} (all day)", compact_date(start));
    }
    let start_compact = compact_datetime(start);
    match field_str(event, "end") {
        Some(end) if !end.trim().is_empty() && end != start => {
            format!("{start_compact}–{}", compact_datetime(end))
        }
        _ => start_compact,
    }
}

/// Attendee count phrase when the `attendees` array is present.
fn attendee_count(event: &Value) -> Option<String> {
    let attendees = value_array(event, "attendees")?;
    let count = attendees.len();
    let omitted = value_i64(event, "attendeesOmitted").unwrap_or(0);
    let shown = if omitted > 0 {
        format!("{}+{} attendees", count, omitted)
    } else if count == 1 {
        "1 attendee".to_string()
    } else {
        format!("{count} attendees")
    };
    Some(shown)
}

/// One calendar event line: compact date/time (or all-day), title,
/// location/conference URL, response status, attendee count, and ID.
fn event_line(event: &Value) -> Option<String> {
    if !event.is_object() {
        return None;
    }
    let id = field_str(event, "id").unwrap_or_default();
    let title_raw = value_str(event, "title").unwrap_or_default();
    if id.is_empty() && title_raw.trim().is_empty() && field_str(event, "start").is_none() {
        return None;
    }
    let title = if title_raw.trim().is_empty() {
        "(no title)".to_string()
    } else {
        one_line(title_raw, 120)
    };
    let when = event_when(event);
    let mut line = title;
    let mut details: Vec<String> = Vec::new();
    if !when.trim().is_empty() && when.trim() != "(all day)" {
        details.push(when);
    }
    if let Some(location) = field_str(event, "location") {
        details.push(one_line(location, 120));
    }
    if let Some(url) = field_str(event, "conferenceUrl") {
        details.push(one_line(url, 120));
    }
    if let Some(status) = field_str(event, "responseStatus") {
        details.push(format!("response: {}", one_line(status, 40)));
    }
    if let Some(count) = attendee_count(event) {
        details.push(count);
    }
    if !details.is_empty() {
        line.push_str(&format!(" ({})", details.join(", ")));
    }
    if !id.is_empty() {
        line.push(' ');
        line.push_str(id);
    }
    Some(line)
}

/// Detail lines for one event (single-event tools).
fn event_detail_lines(event: &Value) -> Option<Vec<String>> {
    if !event.is_object() {
        return None;
    }
    let title = field_str(event, "title").map(|t| one_line(t, 160));
    let when = event_when(event);
    if title.is_none() && when.is_empty() && field_str(event, "id").is_none() {
        return None;
    }
    let title = title.unwrap_or_else(|| "(untitled event)".to_string());
    let first = if when.is_empty() {
        title
    } else {
        format!("{when} {title}")
    };
    let mut lines = vec![first];
    for (label, key) in [
        ("Location", "location"),
        ("Conference", "conferenceUrl"),
        ("Response", "responseStatus"),
        ("Calendar", "calendarId"),
        ("Account", "accountId"),
        ("Series", "seriesId"),
    ] {
        if let Some(text) = field_str(event, key) {
            lines.push(format!("{label}: {}", truncate(text.trim(), 200)));
        }
    }
    if let Some(attendees) = value_array(event, "attendees") {
        if !attendees.is_empty() {
            let names = str_array(event, "attendees");
            lines.push(format!(
                "Attendees ({}): {}",
                attendees.len(),
                truncate(&names.join(", "), 200)
            ));
        }
    }
    if let Some(description) = field_str(event, "description") {
        lines.push(format!(
            "Description: {}",
            truncate(description.trim(), 500)
        ));
    }
    if let Some(id) = field_str(event, "id") {
        lines.push(format!("ID: {id}"));
    }
    Some(lines)
}

/// Error lines for a calendar result (`errors` array of strings).
fn push_event_errors(lines: &mut Vec<String>, data: &Value) {
    if let Some(errors) = value_array(data, "errors") {
        for error in errors {
            match error.as_str() {
                Some(text) if !text.trim().is_empty() => {
                    lines.push(format!("Error: {}", one_line(text, 200)));
                }
                Some(_) => {}
                None => lines.push(format!("Error: {error}")),
            }
        }
    }
}

// ---- mail -------------------------------------------------------------------

fn render_threads_text(data: &Value, search: bool) -> Option<String> {
    let threads = value_array(data, "threads")?;
    let mut lines: Vec<String> = Vec::new();
    for thread in threads {
        push_thread_lines(&mut lines, thread);
    }
    if threads.is_empty() {
        lines.push("No threads found.".to_string());
    } else if lines.is_empty() {
        return None;
    }
    if let Some(note) = field_str(data, "cacheNote") {
        lines.push(format!("Note: {}", one_line(note, 200)));
    }
    if search {
        if let Some(summary) = data.get("serverSearch") {
            if summary.is_object() {
                let status = value_str(summary, "status").unwrap_or_default();
                let fetched = num_display(summary, "fetched").unwrap_or_default();
                let mut line = format!("Server search: {status}");
                if !fetched.is_empty() {
                    line.push_str(&format!(" ({fetched} accounts)"));
                }
                lines.push(line);
                let reasons = str_array(summary, "reasons");
                if !reasons.is_empty() {
                    lines.push(format!("  Reasons: {}", reasons.join("; ")));
                }
                if let Some(error) = field_str(summary, "error") {
                    lines.push(format!("  Error: {}", one_line(error, 200)));
                }
            }
        }
    }
    push_has_more(
        &mut lines,
        data,
        "More threads available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

/// Message header lines shared by `get_thread` messages and
/// `get_message`.
fn push_message_headers(lines: &mut Vec<String>, message: &Value) {
    if let Some(sender) = field_str(message, "sender") {
        lines.push(format!("From: {}", one_line(sender, 200)));
    }
    let recipients = str_array(message, "recipients");
    if !recipients.is_empty() {
        lines.push(format!("To: {}", truncate(&recipients.join(", "), 200)));
    }
    let cc = str_array(message, "cc");
    if !cc.is_empty() {
        lines.push(format!("Cc: {}", truncate(&cc.join(", "), 200)));
    }
    if let Some(sent_at) = field_str(message, "sentAt") {
        lines.push(format!("Date: {}", compact_datetime(sent_at)));
    }
    if let Some(id) = field_str(message, "id") {
        lines.push(format!("ID: {id}"));
    }
}

/// Body lines for one message, with truncation/folding notes.
fn push_message_body(lines: &mut Vec<String>, message: &Value) {
    if let Some(body) = value_str(message, "bodyText") {
        let body = body.trim_end();
        if !body.is_empty() {
            lines.push(String::new());
            lines.push(body.to_string());
        }
    }
    if value_bool(message, "truncated") == Some(true) {
        lines.push("(body truncated)".to_string());
    }
    if value_bool(message, "quotedFolded") == Some(true) {
        lines.push("(quoted history folded)".to_string());
    }
}

fn render_get_thread_text(data: &Value) -> Option<String> {
    let thread = data.get("thread")?;
    if !thread.is_object() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    push_thread_lines(&mut lines, thread);
    if lines.is_empty() {
        return None;
    }
    if let Some(messages) = value_array(data, "messages") {
        for message in messages {
            if !message.is_object() {
                continue;
            }
            lines.push(String::new());
            push_message_headers(&mut lines, message);
            push_message_body(&mut lines, message);
        }
    }
    if let Some(older) = value_array(data, "olderHeaders") {
        if !older.is_empty() {
            lines.push(String::new());
            lines.push("Older messages:".to_string());
            for header in older {
                if !header.is_object() {
                    continue;
                }
                let sender = value_str(header, "sender").unwrap_or_default();
                let sent_at = field_str(header, "sentAt").map(compact_datetime);
                let id = value_str(header, "id").unwrap_or_default();
                let mut line = format!("- {sender}");
                if let Some(sent_at) = sent_at {
                    line.push_str(&format!(" {sent_at}"));
                }
                if !id.trim().is_empty() {
                    line.push(' ');
                    line.push_str(id.trim());
                }
                lines.push(line);
            }
        }
    }
    if let Some(total) = value_i64(data, "totalMessages") {
        lines.push(format!("Total messages: {total}"));
    }
    push_has_more(
        &mut lines,
        data,
        "More messages available; raise --offset to see older messages.",
    );
    Some(lines.join("\n"))
}

fn render_get_message_text(data: &Value) -> Option<String> {
    let message = data.get("message")?;
    if !message.is_object() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    push_message_headers(&mut lines, message);
    if let Some(thread_id) = field_str(message, "threadId") {
        lines.push(format!("Thread: {thread_id}"));
    }
    push_message_body(&mut lines, message);
    if let Some(attachments) = value_array(message, "attachments") {
        if !attachments.is_empty() {
            lines.push(String::new());
            lines.push("Attachments:".to_string());
            for attachment in attachments {
                if !attachment.is_object() {
                    continue;
                }
                let name = value_str(attachment, "filename").unwrap_or("(unnamed)");
                let mime = value_str(attachment, "mimeType").unwrap_or_default();
                let size = num_display(attachment, "size").unwrap_or_default();
                let id = value_str(attachment, "id").unwrap_or_default();
                let mut line = format!("- {}", one_line(name, 120));
                let mut details: Vec<String> = Vec::new();
                if !mime.trim().is_empty() {
                    details.push(mime.to_string());
                }
                if !size.is_empty() {
                    details.push(format!("{size} bytes"));
                }
                if !details.is_empty() {
                    line.push_str(&format!(" ({})", details.join(", ")));
                }
                if !id.trim().is_empty() {
                    line.push(' ');
                    line.push_str(id.trim());
                }
                lines.push(line);
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn render_attachment_text(data: &Value) -> Option<String> {
    if !data.is_object() {
        return None;
    }
    if data.get("text").is_none() && data.get("filename").is_none() {
        return None;
    }
    if let Some(raw) = data.get("text") {
        if !raw.is_string() {
            return None;
        }
    }
    if let Some(raw) = data.get("filename") {
        if !raw.is_string() && !raw.is_null() {
            return None;
        }
    }
    let mut lines: Vec<String> = Vec::new();
    let filename = value_str(data, "filename").unwrap_or_default();
    let mime = value_str(data, "mimeType").unwrap_or_default();
    let mut heading = filename.trim().to_string();
    if heading.is_empty() {
        heading = "Attachment".to_string();
    }
    if !mime.trim().is_empty() {
        heading.push_str(&format!(" ({})", mime.trim()));
    }
    lines.push(heading);
    if let Some(text) = value_str(data, "text") {
        let text = text.trim_end();
        if !text.is_empty() {
            lines.push(String::new());
            lines.push(text.to_string());
        }
    }
    if value_bool(data, "truncated") == Some(true) {
        lines.push("(text truncated)".to_string());
    }
    Some(lines.join("\n"))
}

fn render_labels_text(data: &Value) -> Option<String> {
    let labels = value_array(data, "labels")?;
    if labels.is_empty() {
        return Some("No labels found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for label in labels {
        if !label.is_object() {
            continue;
        }
        let name = field_str(label, "name").unwrap_or_default();
        let id = field_str(label, "id").unwrap_or_default();
        if name.is_empty() && id.is_empty() {
            continue;
        }
        let mut line = format!(
            "- {}",
            if name.is_empty() {
                "(unnamed label)"
            } else {
                name
            }
        );
        let mut details: Vec<String> = Vec::new();
        if let Some(kind) = field_str(label, "kind") {
            details.push(kind.to_string());
        }
        if let Some(account) = field_str(label, "accountId") {
            details.push(account.to_string());
        }
        if !details.is_empty() {
            line.push_str(&format!(" ({})", details.join(", ")));
        }
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn render_splits_text(data: &Value) -> Option<String> {
    let splits = value_array(data, "splits")?;
    if splits.is_empty() {
        return Some("No splits found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for split in splits {
        if !split.is_object() {
            continue;
        }
        let name = field_str(split, "name").unwrap_or_default();
        let id = field_str(split, "id").unwrap_or_default();
        if name.is_empty() && id.is_empty() {
            continue;
        }
        let mut line = format!(
            "- {}",
            if name.is_empty() {
                "(unnamed split)"
            } else {
                name
            }
        );
        let kind = value_str(split, "matchKind").unwrap_or_default();
        let value = value_str(split, "matchValue").unwrap_or_default();
        let matcher = join_nonempty(&[kind.trim(), value.trim()], ": ");
        if !matcher.is_empty() {
            line.push_str(&format!(" — {matcher}"));
        }
        let mut details: Vec<String> = Vec::new();
        if let Some(unread) = num_display(split, "unreadCount") {
            details.push(format!("{unread} unread"));
        }
        if let Some(total) = num_display(split, "totalCount") {
            details.push(format!("{total} total"));
        }
        if let Some(account) = field_str(split, "accountId") {
            details.push(account.to_string());
        }
        if !details.is_empty() {
            line.push_str(&format!(" ({})", details.join(", ")));
        }
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// `{key: [ids]}` results (`updated`/`trashed`/`snoozed`/`returned`).
fn render_id_list_text(data: &Value, key: &str, verb: &str, empty: &str) -> Option<String> {
    let ids = value_array(data, key)?;
    let ids: Vec<String> = ids
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        // An array of non-strings is an unexpected shape, not an
        // empty success (unless it really was empty).
        if value_array(data, key).is_some_and(|raw| raw.is_empty()) {
            return Some(empty.to_string());
        }
        return None;
    }
    Some(format!(
        "{verb} {} thread(s): {}",
        ids.len(),
        ids.join(", ")
    ))
}

fn render_message_trust_text(data: &Value) -> Option<String> {
    if !data.is_object() {
        return None;
    }
    let has_available = data.get("available").is_some();
    let trust = data.get("trust");
    if !has_available && trust.is_none() {
        return None;
    }
    let available = match data.get("available") {
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => return None,
        None => None,
    };
    if let Some(raw) = trust {
        if !raw.is_object() && !raw.is_null() {
            return None;
        }
    }
    if available == Some(false) {
        return Some("No trust information available.".to_string());
    }
    let Some(trust) = trust.filter(|value| value.is_object()) else {
        return Some("No trust information available.".to_string());
    };
    let mut lines: Vec<String> = Vec::new();
    if let Some(domain) = field_str(trust, "fromDomain") {
        lines.push(format!("From domain: {domain}"));
    }
    if let Some(reply_to) = field_str(trust, "replyTo") {
        lines.push(format!("Reply-To: {reply_to}"));
    }
    if let Some(auth) = trust.get("authentication") {
        if auth.is_object() {
            for (label, key) in [("SPF", "spf"), ("DKIM", "dkim"), ("DMARC", "dmarc")] {
                if let Some(verdict) = field_str(auth, key) {
                    lines.push(format!("{label}: {verdict}"));
                }
            }
            let dkim_domains = str_array(auth, "dkimDomains");
            if !dkim_domains.is_empty() {
                lines.push(format!("DKIM domains: {}", dkim_domains.join(", ")));
            }
            let spf_domains = str_array(auth, "spfDomains");
            if !spf_domains.is_empty() {
                lines.push(format!("SPF domains: {}", spf_domains.join(", ")));
            }
            match value_bool(auth, "dkimAligned") {
                Some(true) => lines.push("DKIM aligned: yes".to_string()),
                Some(false) => lines.push("DKIM aligned: no".to_string()),
                None => {}
            }
        }
    }
    if let Some(smime) = trust.get("smime") {
        if smime.is_object() {
            let kind = value_str(smime, "kind").unwrap_or_default();
            let status = value_str(smime, "status").unwrap_or_default();
            let mut heading = "S/MIME:".to_string();
            let label = join_nonempty(&[kind.trim(), status.trim()], " ");
            if !label.is_empty() {
                heading.push(' ');
                heading.push_str(&label);
            }
            lines.push(heading);
            if value_bool(smime, "provisional") == Some(true) {
                lines.push("  Provisional: yes".to_string());
            }
            for (label, key) in [
                ("Digest", "digestAlgorithm"),
                ("Signature", "signatureAlgorithm"),
                ("Signing time", "signingTime"),
                ("Verified at", "verifiedAt"),
            ] {
                if let Some(text) = field_str(smime, key) {
                    lines.push(format!("  {label}: {text}"));
                }
            }
            if let Some(cert) = smime.get("certificate") {
                if cert.is_object() {
                    if let Some(subject) = field_str(cert, "subject") {
                        lines.push(format!("  Certificate subject: {subject}"));
                    }
                    if let Some(issuer) = field_str(cert, "issuer") {
                        lines.push(format!("  Certificate issuer: {issuer}"));
                    }
                    if let Some(not_after) = field_str(cert, "notAfter") {
                        lines.push(format!(
                            "  Certificate expires: {}",
                            compact_datetime(not_after)
                        ));
                    }
                }
            }
        }
    }
    if lines.is_empty() {
        Some("No trust information available.".to_string())
    } else {
        Some(lines.join("\n"))
    }
}

fn render_sender_history_text(data: &Value) -> Option<String> {
    let has_shape = data.get("receivedCount").is_some()
        || data.get("threads").is_some()
        || data.get("inboxThreadIds").is_some();
    if !has_shape || !data.is_object() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    if let Some(received) = num_display(data, "receivedCount") {
        lines.push(format!("Received: {received}"));
    }
    if let Some(read) = num_display(data, "readCount") {
        lines.push(format!("Read: {read}"));
    }
    if let Some(first) = field_str(data, "firstAt") {
        lines.push(format!("First: {}", compact_datetime(first)));
    }
    if let Some(last) = field_str(data, "lastSentAt") {
        lines.push(format!("Last sent: {}", compact_datetime(last)));
    }
    let recent = str_array(data, "recentReceivedAt");
    if !recent.is_empty() {
        let dates: Vec<String> = recent.iter().map(|d| compact_datetime(d)).collect();
        lines.push(format!("Recent received: {}", dates.join(", ")));
    }
    let inbox = str_array(data, "inboxThreadIds");
    if !inbox.is_empty() {
        lines.push(format!("Inbox threads: {}", inbox.join(", ")));
    }
    if let Some(threads) = value_array(data, "threads") {
        if !threads.is_empty() {
            lines.push("Threads:".to_string());
            for thread in threads {
                if !thread.is_object() {
                    continue;
                }
                let subject = field_str(thread, "subject")
                    .map(|s| one_line(s, 120))
                    .unwrap_or_else(|| "(no subject)".to_string());
                let sent_at = field_str(thread, "sentAt").map(compact_datetime);
                let snippet = field_str(thread, "snippet").map(|s| one_line(s, 120));
                let id = field_str(thread, "threadId").unwrap_or_default();
                let mut line = format!("- {subject}");
                let mut details: Vec<String> = Vec::new();
                if let Some(sent_at) = sent_at {
                    if !sent_at.is_empty() {
                        details.push(sent_at);
                    }
                }
                if let Some(snippet) = snippet {
                    if !snippet.is_empty() {
                        details.push(snippet);
                    }
                }
                if !id.is_empty() {
                    details.push(id.to_string());
                }
                if !details.is_empty() {
                    line.push_str(&format!(" ({})", details.join(", ")));
                }
                lines.push(line);
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

// ---- drafts -----------------------------------------------------------------

fn render_drafts_text(data: &Value) -> Option<String> {
    let drafts = value_array(data, "drafts")?;
    if drafts.is_empty() {
        return Some("No drafts found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for draft in drafts {
        if !draft.is_object() {
            continue;
        }
        let subject_raw = value_str(draft, "subject").unwrap_or_default();
        let id = field_str(draft, "id").unwrap_or_default();
        if subject_raw.trim().is_empty() && id.is_empty() {
            continue;
        }
        let subject = if subject_raw.trim().is_empty() {
            "(no subject)".to_string()
        } else {
            one_line(subject_raw, 120)
        };
        let mut line = format!("- {subject}");
        let mut details: Vec<String> = Vec::new();
        if let Some(to) = field_str(draft, "to") {
            details.push(format!("to {}", one_line(to, 80)));
        }
        if let Some(mode) = field_str(draft, "mode") {
            details.push(mode.to_string());
        }
        if let Some(updated) = num_display(draft, "updatedAt") {
            details.push(updated);
        }
        if value_bool(draft, "hasAttachments") == Some(true) {
            details.push("has attachments".to_string());
        }
        if !details.is_empty() {
            line.push_str(&format!(" ({})", details.join(", ")));
        }
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
        if let Some(preview) = field_str(draft, "preview") {
            let preview = one_line(preview, 120);
            if !preview.is_empty() {
                lines.push(format!("  {preview}"));
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More drafts available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

/// Detail lines for a draft detail object (`DraftDetail`).
fn draft_detail_lines(draft: &Value) -> Option<Vec<String>> {
    if !draft.is_object() {
        return None;
    }
    let id = field_str(draft, "id").unwrap_or_default();
    let subject_raw = value_str(draft, "subject").unwrap_or_default();
    if id.is_empty() && subject_raw.trim().is_empty() && draft.get("bodyText").is_none() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    if subject_raw.trim().is_empty() {
        lines.push("(no subject)".to_string());
    } else {
        lines.push(one_line(subject_raw, 200));
    }
    if !id.is_empty() {
        lines.push(format!("ID: {id}"));
    }
    for (label, key) in [
        ("From", "from"),
        ("To", "to"),
        ("Cc", "cc"),
        ("Bcc", "bcc"),
        ("Account", "account"),
        ("Mode", "mode"),
        ("Thread", "threadId"),
    ] {
        if let Some(text) = field_str(draft, key) {
            lines.push(format!("{label}: {}", truncate(text.trim(), 200)));
        }
    }
    if let Some(revision) = num_display(draft, "revision") {
        lines.push(format!("Revision: {revision}"));
    }
    if let Some(updated) = num_display(draft, "updatedAt") {
        lines.push(format!("Updated: {updated}"));
    }
    if let Some(body) = value_str(draft, "bodyText").or_else(|| value_str(draft, "body")) {
        let body = body.trim_end();
        if !body.is_empty() {
            lines.push(String::new());
            lines.push(body.to_string());
        }
    }
    if value_bool(draft, "truncated") == Some(true) {
        lines.push("(body truncated)".to_string());
    }
    if let Some(attachments) = value_array(draft, "attachments") {
        if !attachments.is_empty() {
            lines.push(String::new());
            lines.push("Attachments:".to_string());
            for attachment in attachments {
                if !attachment.is_object() {
                    continue;
                }
                let name = value_str(attachment, "filename").unwrap_or("(unnamed)");
                let mime = value_str(attachment, "mimeType").unwrap_or_default();
                let size = num_display(attachment, "size").unwrap_or_default();
                let aid = value_str(attachment, "id").unwrap_or_default();
                let mut line = format!("- {}", one_line(name, 120));
                let mut details: Vec<String> = Vec::new();
                if !mime.trim().is_empty() {
                    details.push(mime.to_string());
                }
                if !size.is_empty() {
                    details.push(format!("{size} bytes"));
                }
                if !details.is_empty() {
                    line.push_str(&format!(" ({})", details.join(", ")));
                }
                if !aid.trim().is_empty() {
                    line.push(' ');
                    line.push_str(aid.trim());
                }
                lines.push(line);
            }
        }
    }
    Some(lines)
}

fn render_draft_detail_text(data: &Value) -> Option<String> {
    let draft = data.get("draft")?;
    draft_detail_lines(draft).map(|lines| lines.join("\n"))
}

fn render_discard_draft_text(data: &Value) -> Option<String> {
    let id = field_str(data, "discardedId").or_else(|| field_str(data, "id"))?;
    Some(format!("Discarded draft {id}"))
}

/// `status`/`draftId`/`approvalId`/`proposalId`/`outboxId`/`detail`
/// results (`send_draft`, `get_send_status`, `cancel_send`).
fn render_send_result_text(data: &Value) -> Option<String> {
    let status = field_str(data, "status");
    let draft_id = field_str(data, "draftId");
    if status.is_none() && draft_id.is_none() && data.get("outboxId").is_none() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    if let Some(status) = status {
        lines.push(format!("Status: {status}"));
    }
    for (label, key) in [
        ("Draft", "draftId"),
        ("Approval", "approvalId"),
        ("Proposal", "proposalId"),
        ("Outbox", "outboxId"),
    ] {
        if let Some(text) = field_str(data, key) {
            lines.push(format!("{label}: {text}"));
        }
    }
    if let Some(detail) = field_str(data, "detail") {
        lines.push(format!("Detail: {}", one_line(detail, 200)));
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn render_snippets_text(data: &Value) -> Option<String> {
    let snippets = value_array(data, "snippets")?;
    if snippets.is_empty() {
        return Some("No snippets found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for snippet in snippets {
        if !snippet.is_object() {
            continue;
        }
        let name = field_str(snippet, "name").unwrap_or_default();
        let id = field_str(snippet, "id").unwrap_or_default();
        if name.is_empty() && id.is_empty() {
            continue;
        }
        let mut line = format!(
            "- {}",
            if name.is_empty() {
                "(unnamed snippet)"
            } else {
                name
            }
        );
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
        if let Some(body) = field_str(snippet, "body") {
            let body = one_line(body, 120);
            if !body.is_empty() {
                lines.push(format!("  {body}"));
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

// ---- tasks ------------------------------------------------------------------

fn render_tasks_text(data: &Value) -> Option<String> {
    let tasks = value_array(data, "tasks")?;
    if tasks.is_empty() {
        return Some("No tasks found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for task in tasks {
        if let Some(line) = task_line(task) {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More tasks available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

/// Detail lines for one task (`create_task` / `update_task`).
fn task_detail_lines(task: &Value) -> Option<Vec<String>> {
    let first = task_line(task)?;
    let mut lines = vec![first];
    if let Some(notes) = field_str(task, "notes") {
        lines.push(format!("Notes: {}", truncate(notes.trim(), 500)));
    }
    for (label, key) in [
        ("Kind", "kind"),
        ("Status", "status"),
        ("Due kind", "dueKind"),
        ("Due", "dueValue"),
        ("Account", "accountId"),
        ("Thread", "threadId"),
        ("Goal", "goalId"),
        ("Created", "createdAt"),
        ("Updated", "updatedAt"),
        ("Completed", "completedAt"),
    ] {
        if let Some(text) = field_str(task, key) {
            let shown = if key == "dueValue" {
                if value_str(task, "dueKind") == Some("date") {
                    compact_date(text)
                } else {
                    compact_datetime(text)
                }
            } else {
                text.trim().to_string()
            };
            lines.push(format!("{label}: {shown}"));
        }
    }
    if let Some(id) = field_str(task, "id") {
        lines.push(format!("ID: {id}"));
    }
    Some(lines)
}

fn render_task_detail_text(data: &Value) -> Option<String> {
    let task = data.get("task")?;
    task_detail_lines(task).map(|lines| lines.join("\n"))
}

fn render_promises_text(data: &Value) -> Option<String> {
    let promises = value_array(data, "promises")?;
    if promises.is_empty() {
        return Some("No open promises.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for promise in promises {
        if let Some(line) = promise_line(promise) {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More promises available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

fn render_get_today_text(data: &Value) -> Option<String> {
    let has_section = data.get("today").is_some()
        || data.get("openPromises").is_some()
        || data.get("dueTasks").is_some()
        || data.get("date").is_some();
    if !has_section || !data.is_object() {
        return None;
    }
    for key in ["today", "openPromises", "dueTasks"] {
        if let Some(raw) = data.get(key) {
            if !raw.is_array() && !raw.is_null() {
                return None;
            }
        }
    }
    if let Some(raw) = data.get("date") {
        if !raw.is_string() && !raw.is_null() {
            return None;
        }
    }
    let mut lines: Vec<String> = Vec::new();
    match field_str(data, "date") {
        Some(date) => lines.push(format!("Today: {}", compact_date(date))),
        None => lines.push("Today:".to_string()),
    }
    if let Some(total) = num_display(data, "todayTotal") {
        lines.push(format!("Today total: {total}"));
    }
    // Today's mail.
    lines.push("Today's mail:".to_string());
    match value_array(data, "today") {
        Some(threads) if !threads.is_empty() => {
            for thread in threads {
                push_thread_lines(&mut lines, thread);
            }
        }
        _ => lines.push("  None".to_string()),
    }
    // Open promises.
    lines.push("Open promises:".to_string());
    match value_array(data, "openPromises") {
        Some(promises) if !promises.is_empty() => {
            for promise in promises {
                if let Some(line) = promise_line(promise) {
                    lines.push(line);
                }
            }
        }
        _ => lines.push("  None".to_string()),
    }
    // Due tasks.
    lines.push("Due tasks:".to_string());
    match value_array(data, "dueTasks") {
        Some(tasks) if !tasks.is_empty() => {
            for task in tasks {
                if let Some(line) = task_line(task) {
                    lines.push(line);
                }
            }
        }
        _ => lines.push("  None".to_string()),
    }
    push_has_more(
        &mut lines,
        data,
        "More items available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

// ---- notes ------------------------------------------------------------------

/// Detail lines for a note object (`NoteDetail` or `NoteWriteOut`).
fn note_detail_lines(note: &Value) -> Option<Vec<String>> {
    if !note.is_object() {
        return None;
    }
    let id = field_str(note, "id").unwrap_or_default();
    let title_raw = value_str(note, "title").unwrap_or_default();
    let body = value_str(note, "body");
    if id.is_empty() && title_raw.trim().is_empty() && body.is_none() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    let title = if title_raw.trim().is_empty() {
        "(untitled note)".to_string()
    } else {
        one_line(title_raw, 200)
    };
    let mut heading = title;
    if value_bool(note, "starred") == Some(true) {
        heading = format!("[*] {heading}");
    }
    lines.push(heading);
    if !id.is_empty() {
        lines.push(format!("ID: {id}"));
    }
    if let Some(daily) = field_str(note, "dailyDate") {
        lines.push(format!("Daily date: {}", compact_date(daily)));
    }
    if let Some(created) = field_str(note, "createdAt") {
        lines.push(format!("Created: {}", compact_datetime(created)));
    }
    if let Some(updated) = field_str(note, "updatedAt") {
        lines.push(format!("Updated: {}", compact_datetime(updated)));
    }
    if let Some(body) = body {
        let body = body.trim_end();
        if !body.is_empty() {
            lines.push(String::new());
            lines.push(body.to_string());
        }
    }
    if value_bool(note, "truncated") == Some(true) {
        lines.push("(note truncated)".to_string());
    }
    Some(lines)
}

fn render_note_detail_text(data: &Value) -> Option<String> {
    let note = data.get("note")?;
    note_detail_lines(note).map(|lines| lines.join("\n"))
}

fn render_list_notes_text(data: &Value) -> Option<String> {
    let notes = value_array(data, "notes");
    let daily_dates = value_array(data, "dailyDates").map(|dates| {
        dates
            .iter()
            .filter_map(Value::as_str)
            .filter(|d| !d.trim().is_empty())
            .map(str::to_string)
            .collect::<Vec<String>>()
    });
    if notes.is_none() && daily_dates.is_none() {
        return None;
    }
    let notes = notes.unwrap_or(&[]);
    if notes.is_empty() {
        if let Some(dates) = &daily_dates {
            if !dates.is_empty() {
                let mut lines: Vec<String> = vec!["Daily notes:".to_string()];
                for date in dates {
                    lines.push(format!("- {}", compact_date(date)));
                }
                push_has_more(
                    &mut lines,
                    data,
                    "More notes available; narrow the list or raise --offset.",
                );
                return Some(lines.join("\n"));
            }
        }
        return Some("No notes found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for note in notes {
        if !note.is_object() {
            continue;
        }
        let title_raw = value_str(note, "title").unwrap_or_default();
        let id = field_str(note, "id").unwrap_or_default();
        if title_raw.trim().is_empty() && id.is_empty() {
            continue;
        }
        let title = if title_raw.trim().is_empty() {
            "(untitled note)".to_string()
        } else {
            one_line(title_raw, 120)
        };
        let mut line = if value_bool(note, "starred") == Some(true) {
            format!("[*] {title}")
        } else {
            format!("- {title}")
        };
        let mut details: Vec<String> = Vec::new();
        if let Some(daily) = field_str(note, "dailyDate") {
            details.push(compact_date(daily));
        }
        if let Some(updated) = field_str(note, "updatedAt") {
            details.push(compact_datetime(updated));
        }
        if !details.is_empty() {
            line.push_str(&format!(" ({})", details.join(", ")));
        }
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
        if let Some(preview) = field_str(note, "preview") {
            let preview = one_line(preview, 120);
            if !preview.is_empty() {
                lines.push(format!("  {preview}"));
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More notes available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

fn render_search_notes_text(data: &Value) -> Option<String> {
    let notes = value_array(data, "notes")?;
    if notes.is_empty() {
        return Some("No notes found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for note in notes {
        if !note.is_object() {
            continue;
        }
        let title_raw = value_str(note, "title").unwrap_or_default();
        let id = field_str(note, "id").unwrap_or_default();
        if title_raw.trim().is_empty() && id.is_empty() {
            continue;
        }
        let title = if title_raw.trim().is_empty() {
            "(untitled note)".to_string()
        } else {
            one_line(title_raw, 120)
        };
        let mut line = if value_bool(note, "starred") == Some(true) {
            format!("[*] {title}")
        } else {
            format!("- {title}")
        };
        if let Some(daily) = field_str(note, "dailyDate") {
            line.push_str(&format!(" ({})", compact_date(daily)));
        }
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
        if let Some(snippet) = field_str(note, "matchSnippet") {
            let snippet = one_line(snippet, 120);
            if !snippet.is_empty() {
                lines.push(format!("  {snippet}"));
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More notes available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

fn render_get_daily_note_text(data: &Value) -> Option<String> {
    if data.get("exists").is_none() && data.get("note").is_none() {
        return None;
    }
    if value_bool(data, "exists") == Some(false) {
        return Some("No daily note for this date.".to_string());
    }
    match data.get("note") {
        Some(note) if note.is_object() => note_detail_lines(note).map(|lines| lines.join("\n")),
        _ => None,
    }
}

fn render_add_to_note_text(data: &Value) -> Option<String> {
    let note = data.get("note")?;
    let mut lines = note_detail_lines(note)?;
    let note_id = field_str(note, "id").unwrap_or_default();
    let mut summary = String::new();
    if value_bool(data, "createdNote") == Some(true) {
        summary = format!("Created note {note_id}");
    } else if value_bool(data, "added") == Some(true) {
        summary = format!("Added to note {note_id}");
    }
    if summary.is_empty() {
        summary = format!("Note {note_id}");
    }
    match (value_bool(data, "added"), value_bool(data, "createdNote")) {
        (Some(added), Some(created)) => {
            summary.push_str(&format!(" (added: {added}, createdNote: {created})"));
        }
        (Some(added), None) => summary.push_str(&format!(" (added: {added})")),
        (None, Some(created)) => summary.push_str(&format!(" (createdNote: {created})")),
        (None, None) => {}
    }
    lines.insert(0, summary);
    Some(lines.join("\n"))
}

// ---- calendar ---------------------------------------------------------------

fn render_list_events_text(data: &Value) -> Option<String> {
    let events = value_array(data, "events")?;
    let mut lines: Vec<String> = Vec::new();
    for event in events {
        if let Some(line) = event_line(event) {
            lines.push(line);
        }
    }
    if events.is_empty() {
        lines.push("No events found.".to_string());
    } else if lines.is_empty() {
        return None;
    }
    push_event_errors(&mut lines, data);
    Some(lines.join("\n"))
}

fn render_availability_text(data: &Value) -> Option<String> {
    let candidates = value_array(data, "candidates")?;
    let mut lines: Vec<String> = Vec::new();
    if candidates.is_empty() {
        lines.push("No availability found.".to_string());
    } else {
        for candidate in candidates {
            if !candidate.is_object() {
                continue;
            }
            let start = field_str(candidate, "start").unwrap_or_default();
            let end = field_str(candidate, "end").unwrap_or_default();
            let status = value_str(candidate, "status").unwrap_or_default();
            if start.is_empty() && end.is_empty() && status.trim().is_empty() {
                continue;
            }
            let mut line = format!("- {}–{}", compact_datetime(start), compact_datetime(end));
            if !status.trim().is_empty() {
                line.push_str(&format!(" ({})", status.trim()));
            }
            lines.push(line);
        }
        if lines.is_empty() {
            return None;
        }
    }
    let checked = num_display(data, "checkedCalendarCount");
    let total = num_display(data, "totalCalendarCount");
    match (checked, total) {
        (Some(checked), Some(total)) => {
            lines.push(format!("Checked {checked} of {total} calendars."));
        }
        (Some(checked), None) => lines.push(format!("Checked {checked} calendars.")),
        (None, Some(total)) => lines.push(format!("{total} calendars total.")),
        (None, None) => {}
    }
    let unchecked = str_array(data, "uncheckedCalendars");
    if !unchecked.is_empty() {
        lines.push(format!("Unchecked calendars: {}", unchecked.join(", ")));
    }
    push_event_errors(&mut lines, data);
    Some(lines.join("\n"))
}

/// `CalendarWriteOut` (`create_event` / `update_event`).
fn render_calendar_write_text(data: &Value) -> Option<String> {
    if data.get("status").is_none() && data.get("event").is_none() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    if let Some(status) = field_str(data, "status") {
        lines.push(format!("Status: {status}"));
    }
    for (label, key) in [("Approval", "approvalId"), ("Proposal", "proposalId")] {
        if let Some(text) = field_str(data, key) {
            lines.push(format!("{label}: {text}"));
        }
    }
    if let Some(event) = data.get("event") {
        if event.is_object() {
            if let Some(detail) = event_detail_lines(event) {
                lines.extend(detail);
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn render_respond_event_text(data: &Value) -> Option<String> {
    let event = data.get("event")?;
    event_detail_lines(event).map(|lines| lines.join("\n"))
}

// ---- contacts ---------------------------------------------------------------

fn contact_display_name(contact: &Value) -> String {
    if let Some(name) = field_str(contact, "displayName") {
        return one_line(name, 120);
    }
    let addresses = str_array(contact, "addresses");
    if let Some(first) = addresses.first() {
        return one_line(first, 120);
    }
    if let Some(email) = field_str(contact, "contactEmail") {
        return one_line(email, 120);
    }
    "(unknown contact)".to_string()
}

fn render_search_contacts_text(data: &Value) -> Option<String> {
    let contacts = value_array(data, "contacts");
    let groups = value_array(data, "groups");
    if contacts.is_none() && groups.is_none() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    match contacts {
        Some(contacts) if !contacts.is_empty() => {
            for contact in contacts {
                if !contact.is_object() {
                    continue;
                }
                let name = contact_display_name(contact);
                let id = field_str(contact, "id").unwrap_or_default();
                let mut line = format!("- {name}");
                let mut details: Vec<String> = Vec::new();
                if let Some(company) = field_str(contact, "company") {
                    details.push(one_line(company, 80));
                }
                if let Some(role) = field_str(contact, "role") {
                    details.push(one_line(role, 80));
                }
                let addresses = str_array(contact, "addresses");
                if !addresses.is_empty() {
                    details.push(truncate(&addresses.join(", "), 120));
                }
                if value_bool(contact, "favorite") == Some(true) {
                    details.push("favorite".to_string());
                }
                if !details.is_empty() {
                    line.push_str(&format!(" ({})", details.join(", ")));
                }
                if !id.is_empty() {
                    line.push(' ');
                    line.push_str(id);
                }
                lines.push(line);
            }
        }
        _ => lines.push("No contacts found.".to_string()),
    }
    if let Some(groups) = groups {
        if !groups.is_empty() {
            lines.push("Groups:".to_string());
            for group in groups {
                if !group.is_object() {
                    continue;
                }
                let name = field_str(group, "name").unwrap_or_default();
                let id = field_str(group, "id").unwrap_or_default();
                if name.is_empty() && id.is_empty() {
                    continue;
                }
                let mut line = format!(
                    "- {}",
                    if name.is_empty() {
                        "(unnamed group)"
                    } else {
                        name
                    }
                );
                if let Some(count) = num_display(group, "memberCount") {
                    line.push_str(&format!(" ({count} members)"));
                }
                if !id.is_empty() {
                    line.push(' ');
                    line.push_str(id);
                }
                lines.push(line);
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn render_contact_timeline_text(data: &Value) -> Option<String> {
    let items = value_array(data, "items")?;
    if items.is_empty() {
        return Some("No timeline items found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for item in items {
        if !item.is_object() {
            continue;
        }
        let subject_raw = value_str(item, "subject").unwrap_or_default();
        let thread_id = field_str(item, "threadId").unwrap_or_default();
        if subject_raw.trim().is_empty() && thread_id.is_empty() {
            continue;
        }
        let subject = if subject_raw.trim().is_empty() {
            "(no subject)".to_string()
        } else {
            one_line(subject_raw, 120)
        };
        let mut line = format!("- {subject}");
        let mut details: Vec<String> = Vec::new();
        if let Some(sent_at) = field_str(item, "sentAt") {
            details.push(compact_datetime(sent_at));
        }
        if let Some(snippet) = field_str(item, "snippet") {
            let snippet = one_line(snippet, 120);
            if !snippet.is_empty() {
                details.push(snippet);
            }
        }
        let labels = str_array(item, "labels");
        if !labels.is_empty() {
            details.push(format!("[{}]", labels.join(", ")));
        }
        if !thread_id.is_empty() {
            details.push(thread_id.to_string());
        }
        if !details.is_empty() {
            line.push_str(&format!(" ({})", details.join(", ")));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More timeline items available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

fn render_keep_in_touch_text(data: &Value) -> Option<String> {
    let contacts = value_array(data, "contacts")?;
    if contacts.is_empty() {
        return Some("No keep-in-touch contacts found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for contact in contacts {
        if !contact.is_object() {
            continue;
        }
        let name = contact_display_name(contact);
        let id = field_str(contact, "id").unwrap_or_default();
        let mut line = format!("- {name}");
        let mut details: Vec<String> = Vec::new();
        if let Some(due) = field_str(contact, "keepInTouchDueAt") {
            details.push(format!("due {}", compact_datetime(due)));
        }
        if let Some(birthday) = field_str(contact, "birthday") {
            details.push(format!("birthday {}", compact_date(birthday)));
        }
        if let Some(sent) = num_display(contact, "sentCount") {
            details.push(format!("sent {sent}"));
        }
        if let Some(received) = num_display(contact, "receivedCount") {
            details.push(format!("received {received}"));
        }
        if let Some(company) = field_str(contact, "company") {
            details.push(one_line(company, 80));
        }
        if let Some(role) = field_str(contact, "role") {
            details.push(one_line(role, 80));
        }
        if value_bool(contact, "favorite") == Some(true) {
            details.push("favorite".to_string());
        }
        if !details.is_empty() {
            line.push_str(&format!(" ({})", details.join(", ")));
        }
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More contacts available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

// ---- meetings ---------------------------------------------------------------

/// `durationMs` as `Mm Ss` (whole seconds, clamped at zero).
fn format_duration_ms(duration_ms: i64) -> String {
    let total_seconds = if duration_ms > 0 {
        duration_ms / 1000
    } else {
        0
    };
    format!("{}m {}s", total_seconds / 60, total_seconds % 60)
}

/// Milliseconds as `MM:SS`.
fn format_mm_ss(ms: i64) -> String {
    let total_seconds = if ms > 0 { ms / 1000 } else { 0 };
    format!("{:02}:{:02}", total_seconds / 60, total_seconds % 60)
}

fn render_recordings_text(data: &Value) -> Option<String> {
    let recordings = value_array(data, "recordings")?;
    if recordings.is_empty() {
        return Some("No recordings found.".to_string());
    }
    let mut lines: Vec<String> = Vec::new();
    for recording in recordings {
        if !recording.is_object() {
            continue;
        }
        let title_raw = value_str(recording, "title").unwrap_or_default();
        let id = field_str(recording, "id").unwrap_or_default();
        if title_raw.trim().is_empty() && id.is_empty() {
            continue;
        }
        let title = if title_raw.trim().is_empty() {
            "(untitled recording)".to_string()
        } else {
            one_line(title_raw, 120)
        };
        let mut line = format!("- {title}");
        let mut details: Vec<String> = Vec::new();
        if let Some(duration) = num_i64(recording, "durationMs") {
            details.push(format_duration_ms(duration));
        }
        if value_bool(recording, "hasRecap") == Some(true) {
            details.push("[recap]".to_string());
        }
        if let Some(state) = field_str(recording, "state") {
            details.push(format!("state: {}", one_line(state, 40)));
        }
        if let Some(started) = field_str(recording, "startedAt") {
            details.push(compact_datetime(started));
        }
        if !details.is_empty() {
            line.push_str(&format!(" ({})", details.join(", ")));
        }
        if !id.is_empty() {
            line.push(' ');
            line.push_str(id);
        }
        lines.push(line);
    }
    if lines.is_empty() {
        return None;
    }
    push_has_more(
        &mut lines,
        data,
        "More recordings available; narrow the list or raise --offset.",
    );
    Some(lines.join("\n"))
}

fn render_transcript_text(data: &Value) -> Option<String> {
    let lines_data = value_array(data, "lines")?;
    let mut lines: Vec<String> = Vec::new();
    if let Some(title) = field_str(data, "title") {
        lines.push(one_line(title, 200));
    }
    if let Some(recording_id) = field_str(data, "recordingId") {
        lines.push(format!("Recording: {recording_id}"));
    }
    if let Some(started) = field_str(data, "startedAt") {
        lines.push(format!("Started: {}", compact_datetime(started)));
    }
    if lines_data.is_empty() {
        lines.push("No transcript lines found.".to_string());
    } else {
        for entry in lines_data {
            if !entry.is_object() {
                continue;
            }
            let text = value_str(entry, "text").unwrap_or_default();
            let stamp = format_mm_ss(num_i64(entry, "startMs").unwrap_or(0));
            let speaker = field_str(entry, "speakerLabel")
                .or_else(|| field_str(entry, "speaker"))
                .map(|s| one_line(s, 80));
            if let Some(speaker) = speaker {
                if !speaker.is_empty() {
                    lines.push(format!("[{stamp}] {speaker}: {text}"));
                } else {
                    lines.push(format!("[{stamp}] {text}"));
                }
            } else {
                lines.push(format!("[{stamp}] {text}"));
            }
        }
    }
    if let Some(total) = num_display(data, "totalLines") {
        lines.push(format!("Total lines: {total}"));
    }
    if value_bool(data, "truncated") == Some(true) {
        lines.push("(transcript truncated)".to_string());
    }
    if value_bool(data, "hasMore") == Some(true) {
        match num_display(data, "nextOffset") {
            Some(next) => lines.push(format!(
                "More transcript lines available; raise --offset to {next}."
            )),
            None => lines
                .push("More transcript lines available; raise --offset to see more.".to_string()),
        }
    }
    Some(lines.join("\n"))
}

/// One meeting-context note-source line (title, metadata, and excerpt).
fn note_source_line(source: &Value) -> Option<String> {
    if !source.is_object() {
        return None;
    }
    let title = field_str(source, "title")
        .map(|t| one_line(t, 120))
        .unwrap_or_else(|| "(untitled note)".to_string());
    let mut line = format!("- {title}");
    let mut details: Vec<String> = Vec::new();
    if let Some(kind) = field_str(source, "kind") {
        details.push(kind.to_string());
    }
    if let Some(daily) = field_str(source, "dailyDate") {
        details.push(compact_date(daily));
    }
    if let Some(note_id) = field_str(source, "noteId") {
        details.push(note_id.to_string());
    }
    if !details.is_empty() {
        line.push_str(&format!(" ({})", details.join(", ")));
    }
    if let Some(text) = field_str(source, "text") {
        let excerpt = one_line(text, 200);
        if !excerpt.is_empty() {
            line.push_str(&format!(": {excerpt}"));
            if value_bool(source, "truncated") == Some(true) {
                line.push_str(" (truncated)");
            }
        }
    }
    Some(line)
}

/// Appends one `SectionOut<T>` section helpfully, dispatching the
/// per-item rendering on `kind`.
fn push_meeting_section(
    lines: &mut Vec<String>,
    data: &Value,
    key: &str,
    header: &str,
    kind: &str,
) {
    let Some(section) = data.get(key).filter(|v| v.is_object()) else {
        return;
    };
    lines.push(header.to_string());
    let mut wrote_item = false;
    if let Some(items) = value_array(section, "items") {
        for item in items {
            if !item.is_object() {
                continue;
            }
            let rendered = match kind {
                "note" => note_source_line(item),
                "occurrence" => {
                    let when = field_str(item, "start")
                        .map(compact_datetime)
                        .or_else(|| field_str(item, "date").map(compact_date))
                        .unwrap_or_default();
                    let reference = item.get("reference");
                    let event_id = reference
                        .and_then(|r| field_str(r, "eventId"))
                        .unwrap_or_default();
                    let label = join_nonempty(&[when.as_str(), event_id], " ");
                    let mut line = if label.is_empty() {
                        "- (previous meeting)".to_string()
                    } else {
                        format!("- {label}")
                    };
                    if let Some(sources) = value_array(item, "sources") {
                        let snippets: Vec<String> = sources
                            .iter()
                            .filter_map(|s| {
                                let title = field_str(s, "title").map(|t| one_line(t, 80))?;
                                let text = field_str(s, "text")
                                    .map(|t| one_line(t, 120))
                                    .unwrap_or_default();
                                if text.is_empty() {
                                    Some(title)
                                } else if value_bool(s, "truncated") == Some(true) {
                                    Some(format!("{title}: {text} (truncated)"))
                                } else {
                                    Some(format!("{title}: {text}"))
                                }
                            })
                            .collect();
                        if !snippets.is_empty() {
                            line.push_str(&format!(": {}", snippets.join("; ")));
                        }
                    }
                    Some(line)
                }
                "conversation" => {
                    let subject = field_str(item, "subject")
                        .map(|s| one_line(s, 120))
                        .unwrap_or_else(|| "(no subject)".to_string());
                    let mut line = if value_bool(item, "unread") == Some(true) {
                        format!("[U] - {subject}")
                    } else {
                        format!("- {subject}")
                    };
                    let mut details: Vec<String> = Vec::new();
                    if let Some(when) = field_str(item, "lastMessageAt") {
                        details.push(compact_datetime(when));
                    }
                    if let Some(snippet) = field_str(item, "snippet") {
                        let snippet = one_line(snippet, 120);
                        if !snippet.is_empty() {
                            details.push(snippet);
                        }
                    }
                    if let Some(thread_id) = field_str(item, "threadId") {
                        details.push(thread_id.to_string());
                    }
                    if !details.is_empty() {
                        line.push_str(&format!(" ({})", details.join(", ")));
                    }
                    Some(line)
                }
                "commitment" => {
                    let title = field_str(item, "title")
                        .map(|t| one_line(t, 120))
                        .unwrap_or_else(|| "(untitled)".to_string());
                    let status = value_str(item, "status").unwrap_or_default();
                    let mut details: Vec<String> = Vec::new();
                    if let Some(kind_text) = field_str(item, "kind") {
                        details.push(kind_text.to_string());
                    }
                    if let Some(id) = field_str(item, "id") {
                        details.push(id.to_string());
                    }
                    let mut line = if status.trim().is_empty() {
                        format!("- {title}")
                    } else {
                        format!("- [{status}] {title}")
                    };
                    if !details.is_empty() {
                        line.push_str(&format!(" ({})", details.join(", ")));
                    }
                    Some(line)
                }
                "promise" => promise_line(item),
                "file" => {
                    let name = field_str(item, "filename")
                        .map(|n| one_line(n, 120))
                        .unwrap_or_else(|| "(unnamed file)".to_string());
                    let mut line = format!("- {name}");
                    let mut details: Vec<String> = Vec::new();
                    if let Some(mime) = field_str(item, "mimeType") {
                        details.push(mime.to_string());
                    }
                    if let Some(size) = num_display(item, "size") {
                        details.push(format!("{size} bytes"));
                    }
                    if let Some(label_text) = field_str(item, "contextLabel") {
                        details.push(one_line(label_text, 80));
                    }
                    if !details.is_empty() {
                        line.push_str(&format!(" ({})", details.join(", ")));
                    }
                    Some(line)
                }
                "follow_through" => {
                    let title = field_str(item, "title")
                        .map(|t| one_line(t, 120))
                        .unwrap_or_else(|| "(follow-through)".to_string());
                    let text = field_str(item, "text").map(|t| one_line(t, 160));
                    let mut line = format!("- {title}");
                    if let Some(text) = text {
                        if !text.is_empty() {
                            line.push_str(&format!(" — {text}"));
                        }
                    }
                    Some(line)
                }
                _ => None,
            };
            if let Some(rendered) = rendered {
                lines.push(rendered);
                wrote_item = true;
            }
        }
    }
    if !wrote_item {
        lines.push("  None".to_string());
    }
    if let Some(message) = field_str(section, "message") {
        lines.push(format!("  {}", one_line(message, 200)));
    }
    if let Some(omitted) = value_i64(section, "omitted") {
        if omitted > 0 {
            lines.push(format!("  ({omitted} omitted)"));
        }
    }
}

fn render_meeting_context_text(data: &Value) -> Option<String> {
    let section_keys = [
        "thisMeeting",
        "previousMeetings",
        "seriesNotes",
        "relatedNotes",
        "conversations",
        "commitments",
        "promises",
        "files",
        "followThrough",
    ];
    let has_shape = data.get("reference").is_some()
        || data.get("event").is_some()
        || section_keys.iter().any(|key| data.get(*key).is_some());
    if !has_shape || !data.is_object() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    if let Some(event) = data.get("event").filter(|v| v.is_object()) {
        if let Some(detail) = event_detail_lines(event) {
            lines.extend(detail);
        }
    }
    if lines.is_empty() {
        if let Some(reference) = data.get("reference") {
            if let Some(event_id) = reference.get("eventId").and_then(Value::as_str) {
                if !event_id.trim().is_empty() {
                    lines.push(format!("Meeting {event_id}"));
                }
            }
        }
    }
    if let Some(scope) = value_array(data, "mailScope") {
        if !scope.is_empty() {
            let names = str_array(data, "mailScope");
            if !names.is_empty() {
                lines.push(format!("Mail scope: {}", names.join(", ")));
            }
        }
    }
    push_meeting_section(&mut lines, data, "thisMeeting", "This meeting:", "note");
    push_meeting_section(
        &mut lines,
        data,
        "previousMeetings",
        "Previous meetings:",
        "occurrence",
    );
    push_meeting_section(&mut lines, data, "seriesNotes", "Series notes:", "note");
    push_meeting_section(&mut lines, data, "relatedNotes", "Related notes:", "note");
    push_meeting_section(
        &mut lines,
        data,
        "conversations",
        "Conversations:",
        "conversation",
    );
    push_meeting_section(
        &mut lines,
        data,
        "commitments",
        "Commitments:",
        "commitment",
    );
    push_meeting_section(&mut lines, data, "promises", "Promises:", "promise");
    push_meeting_section(&mut lines, data, "files", "Files:", "file");
    push_meeting_section(
        &mut lines,
        data,
        "followThrough",
        "Follow-through:",
        "follow_through",
    );
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn render_save_follow_through_text(data: &Value) -> Option<String> {
    let note_id = field_str(data, "noteId");
    let operation_id = field_str(data, "operationId");
    if note_id.is_none() && operation_id.is_none() && data.get("section").is_none() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    match note_id {
        Some(note_id) => lines.push(format!("Saved follow-through to note {note_id}.")),
        None => lines.push("Saved follow-through.".to_string()),
    }
    if value_bool(data, "replayed") == Some(true) {
        lines.push("Replayed: yes".to_string());
    }
    if let Some(operation_id) = operation_id {
        lines.push(format!("Operation: {operation_id}"));
    }
    if let Some(updated) = field_str(data, "noteUpdatedAt") {
        lines.push(format!("Note updated: {}", compact_datetime(updated)));
    }
    for (label, key) in [
        ("Task IDs", "taskIds"),
        ("Checklist IDs", "checklistIds"),
        ("Waiting task IDs", "waitingTaskIds"),
    ] {
        let ids = str_array(data, key);
        if !ids.is_empty() {
            lines.push(format!("{label}: {}", ids.join(", ")));
        }
    }
    if let Some(attachment_id) = field_str(data, "attachmentId") {
        lines.push(format!("Attachment: {attachment_id}"));
    }
    if let Some(section) = value_str(data, "section") {
        let section = section.trim_end();
        if !section.is_empty() {
            lines.push(String::new());
            lines.push(section.to_string());
        }
    }
    Some(lines.join("\n"))
}

// ---- dispatch ---------------------------------------------------------------

/// Human-readable text for one domain tool response, or `None` when
/// `tool` is not a domain tool or `data` has an unexpected shape
/// (the caller then falls back to generic pretty JSON).
pub(crate) fn render_domain_text(tool: &str, data: &Value) -> Option<String> {
    match tool {
        // Mail
        "list_threads" => render_threads_text(data, false),
        "search_threads" => render_threads_text(data, true),
        "get_thread" => render_get_thread_text(data),
        "get_message" => render_get_message_text(data),
        "get_attachment_text" => render_attachment_text(data),
        "list_labels" => render_labels_text(data),
        "list_splits" => render_splits_text(data),
        "update_threads" => render_id_list_text(data, "updated", "Updated", "No threads updated."),
        "trash_threads" => render_id_list_text(data, "trashed", "Trashed", "No threads trashed."),
        "snooze_threads" => render_id_list_text(data, "snoozed", "Snoozed", "No threads snoozed."),
        "unsnooze_threads" => {
            render_id_list_text(data, "returned", "Returned", "No threads returned.")
        }
        "get_message_trust" => render_message_trust_text(data),
        "get_sender_history" => render_sender_history_text(data),
        // Drafts
        "list_drafts" => render_drafts_text(data),
        "get_draft" | "create_draft" | "update_draft" => render_draft_detail_text(data),
        "discard_draft" => render_discard_draft_text(data),
        "send_draft" | "get_send_status" | "cancel_send" => render_send_result_text(data),
        "list_snippets" => render_snippets_text(data),
        // Tasks
        "list_tasks" => render_tasks_text(data),
        "create_task" | "update_task" => render_task_detail_text(data),
        "list_open_promises" => render_promises_text(data),
        "get_today" => render_get_today_text(data),
        // Notes
        "list_notes" => render_list_notes_text(data),
        "search_notes" => render_search_notes_text(data),
        "get_note" | "create_note" | "update_note" | "append_daily_note" => {
            render_note_detail_text(data)
        }
        "add_to_note" => render_add_to_note_text(data),
        "get_daily_note" => render_get_daily_note_text(data),
        // Calendar
        "list_events" => render_list_events_text(data),
        "find_availability" => render_availability_text(data),
        "create_event" | "update_event" => render_calendar_write_text(data),
        "respond_to_event" => render_respond_event_text(data),
        // Contacts
        "search_contacts" => render_search_contacts_text(data),
        "get_contact_timeline" => render_contact_timeline_text(data),
        "list_keep_in_touch" => render_keep_in_touch_text(data),
        // Meetings
        "list_recordings" => render_recordings_text(data),
        "get_recording_transcript" => render_transcript_text(data),
        "get_meeting_context" => render_meeting_context_text(data),
        "save_meeting_follow_through" => render_save_follow_through_text(data),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::GlobalOptions;
    use serde_json::json;

    fn render(tool: &str, data: &Value) -> String {
        crate::cli::format::render_tool_text(tool, data)
    }

    fn thread_json() -> Value {
        json!({
            "id": "t1",
            "subject": "Hello world",
            "snippet": "A short snippet",
            "participants": ["Alice <alice@example.com>", "Bob <bob@example.com>"],
            "lastMessageAt": "2026-01-02T15:04:05Z",
            "lastReceivedAt": "2026-01-02T15:04:05Z",
            "unread": true,
            "starred": true,
            "archived": true,
            "trashed": false,
            "labels": ["inbox"],
            "accountId": "you@example.com",
            "hasAttachments": false,
            "snoozedUntil": null,
        })
    }

    #[test]
    fn mail_threads_markers_date_participants_snippet_has_more_and_notes() {
        let text = render(
            "list_threads",
            &json!({"threads": [thread_json()], "hasMore": true}),
        );
        assert!(text.contains("[U]"), "{text}");
        assert!(text.contains("[*]"), "{text}");
        assert!(text.contains("[A]"), "{text}");
        assert!(text.contains("2026-01-02 15:04"), "{text}");
        assert!(text.contains("Alice"), "{text}");
        assert!(text.contains("Bob"), "{text}");
        assert!(text.contains("Hello world"), "{text}");
        assert!(text.contains("A short snippet"), "{text}");
        assert!(text.contains("t1"), "{text}");
        assert!(text.contains("More threads available"), "{text}");

        let searched = render(
            "search_threads",
            &json!({
                "threads": [thread_json()],
                "hasMore": false,
                "cacheNote": "Local cache only; older mail may be missing.",
                "serverSearch": {"status": "complete", "fetched": 2,
                                 "reasons": [], "error": null},
            }),
        );
        assert!(searched.contains("Hello world"), "{searched}");
        assert!(searched.contains("Local cache only"), "{searched}");
        assert!(searched.contains("Server search: complete"), "{searched}");
        assert!(searched.contains("2 accounts"), "{searched}");

        assert_eq!(
            render("list_threads", &json!({"threads": [], "hasMore": false})),
            "No threads found."
        );
        assert_eq!(
            render("search_threads", &json!({"threads": [], "hasMore": false})),
            "No threads found."
        );
    }

    #[test]
    fn mail_detail_labels_splits_and_attachment_text() {
        let thread = render(
            "get_thread",
            &json!({
                "thread": thread_json(),
                "messages": [{
                    "id": "m1", "sender": "Alice <alice@example.com>",
                    "recipients": ["you@example.com"], "cc": [],
                    "sentAt": "2026-01-02T15:04:05Z", "bodyText": "Body text here.",
                    "truncated": false, "quotedFolded": true,
                }],
                "olderHeaders": [{"id": "m0", "sender": "Bob", "sentAt": "2026-01-01T09:00:00Z"}],
                "totalMessages": 2, "hasMore": false,
            }),
        );
        assert!(thread.contains("Hello world"), "{thread}");
        assert!(thread.contains("From: Alice"), "{thread}");
        assert!(thread.contains("Body text here."), "{thread}");
        assert!(thread.contains("quoted history folded"), "{thread}");
        assert!(thread.contains("Older messages:"), "{thread}");
        assert!(thread.contains("m0"), "{thread}");
        assert!(thread.contains("Total messages: 2"), "{thread}");

        let message = render(
            "get_message",
            &json!({"message": {
                "id": "m1", "threadId": "t1", "sender": "Alice",
                "recipients": ["you@example.com"], "cc": ["bob@example.com"],
                "sentAt": "2026-01-02T15:04:05Z", "bodyText": "Full body.",
                "truncated": true, "quotedFolded": false,
                "attachments": [{"id": "a1", "filename": "notes.txt",
                                 "mimeType": "text/plain", "size": 42}],
            }}),
        );
        assert!(message.contains("Full body."), "{message}");
        assert!(message.contains("Thread: t1"), "{message}");
        assert!(message.contains("notes.txt"), "{message}");
        assert!(message.contains("42 bytes"), "{message}");
        assert!(message.contains("body truncated"), "{message}");

        let attachment = render(
            "get_attachment_text",
            &json!({"filename": "notes.txt", "mimeType": "text/plain",
                    "text": "extracted words", "truncated": false}),
        );
        assert!(attachment.contains("notes.txt"), "{attachment}");
        assert!(attachment.contains("extracted words"), "{attachment}");

        let labels = render(
            "list_labels",
            &json!({"labels": [{"accountId": "you@example.com", "id": "l1",
                                 "name": "Receipts", "kind": "user"}]}),
        );
        assert!(labels.contains("Receipts"), "{labels}");
        assert!(labels.contains("l1"), "{labels}");
        assert_eq!(
            render("list_labels", &json!({"labels": []})),
            "No labels found."
        );

        let splits = render(
            "list_splits",
            &json!({"splits": [{"id": "s1", "name": "Family", "matchKind": "from",
                                 "matchValue": "family@example.com",
                                 "accountId": "you@example.com",
                                 "unreadCount": 3, "totalCount": 9}]}),
        );
        assert!(splits.contains("Family"), "{splits}");
        assert!(splits.contains("3 unread"), "{splits}");
        assert!(splits.contains("9 total"), "{splits}");
        assert_eq!(
            render("list_splits", &json!({"splits": []})),
            "No splits found."
        );
    }

    #[test]
    fn mail_mutations_trust_and_sender_history() {
        assert!(render("update_threads", &json!({"updated": ["t1", "t2"]}))
            .contains("Updated 2 thread(s): t1, t2"));
        assert_eq!(
            render("update_threads", &json!({"updated": []})),
            "No threads updated."
        );
        assert!(render("trash_threads", &json!({"trashed": ["t1"]}))
            .contains("Trashed 1 thread(s): t1"));
        assert!(render("snooze_threads", &json!({"snoozed": ["t1"]}))
            .contains("Snoozed 1 thread(s): t1"));
        assert!(render("unsnooze_threads", &json!({"returned": ["t1"]}))
            .contains("Returned 1 thread(s): t1"));

        assert_eq!(
            render(
                "get_message_trust",
                &json!({"available": false, "trust": null})
            ),
            "No trust information available."
        );
        let trust = render(
            "get_message_trust",
            &json!({"available": true, "trust": {
                "fromDomain": "example.com",
                "authentication": {"spf": "pass", "dkim": "pass", "dmarc": "fail",
                                   "dkimDomains": ["example.com"], "spfDomains": [],
                                   "dkimAligned": true},
                "replyTo": "reply@example.com",
                "smime": {"kind": "sign", "status": "valid", "certificate": {
                              "subject": "Alice", "issuer": "Example CA",
                              "sanEmails": [], "notBefore": "2026-01-01T00:00:00Z",
                              "notAfter": "2027-01-01T00:00:00Z", "sha256Fingerprint": "ab"},
                          "digestAlgorithm": "sha256", "signatureAlgorithm": "rsa",
                          "signingTime": null, "verifiedAt": null, "provisional": false},
            }}),
        );
        assert!(trust.contains("From domain: example.com"), "{trust}");
        assert!(trust.contains("SPF: pass"), "{trust}");
        assert!(trust.contains("DMARC: fail"), "{trust}");
        assert!(trust.contains("DKIM aligned: yes"), "{trust}");
        assert!(trust.contains("S/MIME:"), "{trust}");
        assert!(trust.contains("Certificate subject: Alice"), "{trust}");

        let history = render(
            "get_sender_history",
            &json!({
                "receivedCount": 7, "readCount": 5,
                "firstAt": "2025-01-01T00:00:00Z", "lastSentAt": null,
                "recentReceivedAt": ["2026-01-02T15:04:05Z"],
                "inboxThreadIds": ["t9"],
                "threads": [{"threadId": "t9", "subject": "Old thread",
                             "snippet": "hi there", "sentAt": "2026-01-02T15:04:05Z"}],
            }),
        );
        assert!(history.contains("Received: 7"), "{history}");
        assert!(history.contains("Read: 5"), "{history}");
        assert!(history.contains("Old thread"), "{history}");
        assert!(history.contains("t9"), "{history}");
        assert!(history.contains("hi there"), "{history}");
    }

    fn draft_json() -> Value {
        json!({
            "id": "d1", "revision": 3, "account": "you@example.com",
            "from": "you@example.com", "mode": "reply", "threadId": "t1",
            "to": "alice@example.com", "cc": "", "bcc": "",
            "subject": "Re: Hello", "bodyText": "Draft body here.",
            "truncated": false,
            "attachments": [{"id": "a1", "filename": "f.txt",
                             "mimeType": "text/plain", "size": 5}],
            "updatedAt": 1767360000, "preview": "Draft body here.",
            "hasAttachments": true,
        })
    }

    #[test]
    fn drafts_and_snippets_cover_every_tool() {
        let list = render(
            "list_drafts",
            &json!({"drafts": [draft_json()], "hasMore": true}),
        );
        assert!(list.contains("Re: Hello"), "{list}");
        assert!(list.contains("alice@example.com"), "{list}");
        assert!(list.contains("Draft body here."), "{list}");
        assert!(list.contains("d1"), "{list}");
        assert!(list.contains("More drafts available"), "{list}");
        assert_eq!(
            render("list_drafts", &json!({"drafts": [], "hasMore": false})),
            "No drafts found."
        );

        for tool in ["get_draft", "create_draft", "update_draft"] {
            let text = render(tool, &json!({"draft": draft_json()}));
            assert!(text.contains("Re: Hello"), "{tool}: {text}");
            assert!(text.contains("Draft body here."), "{tool}: {text}");
            assert!(text.contains("ID: d1"), "{tool}: {text}");
            assert!(text.contains("Revision: 3"), "{tool}: {text}");
            assert!(text.contains("f.txt"), "{tool}: {text}");
        }

        assert!(
            render("discard_draft", &json!({"discardedId": "d1"})).contains("Discarded draft d1")
        );

        let sent = render(
            "send_draft",
            &json!({"status": "undo_pending", "approvalId": null,
                    "proposalId": null, "outboxId": "o1", "draftId": "d1"}),
        );
        assert!(sent.contains("Status: undo_pending"), "{sent}");
        assert!(sent.contains("Draft: d1"), "{sent}");
        assert!(sent.contains("Outbox: o1"), "{sent}");

        let status = render(
            "get_send_status",
            &json!({"status": "failed", "approvalId": null, "outboxId": "o1",
                    "draftId": "d1", "detail": "SMTP refused"}),
        );
        assert!(status.contains("Status: failed"), "{status}");
        assert!(status.contains("Detail: SMTP refused"), "{status}");

        let canceled = render(
            "cancel_send",
            &json!({"status": "canceled", "outboxId": "o1", "draftId": "d1"}),
        );
        assert!(canceled.contains("Status: canceled"), "{canceled}");

        let snippets = render(
            "list_snippets",
            &json!({"snippets": [{"id": "sn1", "name": "Greeting",
                                   "body": "Hello there,", "createdAt": "2026-01-01"}]}),
        );
        assert!(snippets.contains("Greeting"), "{snippets}");
        assert!(snippets.contains("Hello there,"), "{snippets}");
        assert_eq!(
            render("list_snippets", &json!({"snippets": []})),
            "No snippets found."
        );
    }

    fn task_json(id: &str, title: &str, status: &str) -> Value {
        json!({
            "id": id, "accountId": "you@example.com", "title": title,
            "notes": "Some notes", "kind": "action", "dueKind": "date",
            "dueValue": "2026-01-03", "timeZone": null,
            "repeatIntervalDays": null, "status": status, "threadId": null,
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-02T00:00:00Z",
            "completedAt": null, "goalId": null,
        })
    }

    #[test]
    fn tasks_markers_detail_promises_and_today_brief() {
        let list = render(
            "list_tasks",
            &json!({"tasks": [
                task_json("k1", "Open task", "open"),
                task_json("k2", "Doing task", "in_progress"),
                task_json("k3", "Done task", "completed"),
                task_json("k4", "Dropped task", "cancelled"),
            ], "hasMore": true}),
        );
        assert!(list.contains("[ ] Open task"), "{list}");
        assert!(list.contains("[~] Doing task"), "{list}");
        assert!(list.contains("[x] Done task"), "{list}");
        assert!(list.contains("[-] Dropped task"), "{list}");
        assert!(list.contains("due 2026-01-03"), "{list}");
        assert!(list.contains("More tasks available"), "{list}");
        assert_eq!(
            render("list_tasks", &json!({"tasks": [], "hasMore": false})),
            "No tasks found."
        );

        for tool in ["create_task", "update_task"] {
            let text = render(tool, &json!({"task": task_json("k1", "Open task", "open")}));
            assert!(text.contains("[ ] Open task"), "{tool}: {text}");
            assert!(text.contains("Some notes"), "{tool}: {text}");
            assert!(text.contains("ID: k1"), "{tool}: {text}");
        }

        let promise = json!({
            "thread": thread_json(), "messageId": "m1",
            "sentAt": "2026-01-02T15:04:05Z",
            "recipients": ["alice@example.com"], "excerpt": "I will send it Friday.",
        });
        let promises = render(
            "list_open_promises",
            &json!({"promises": [promise.clone()], "hasMore": false}),
        );
        assert!(promises.contains("Hello world"), "{promises}");
        assert!(promises.contains("I will send it Friday."), "{promises}");
        assert_eq!(
            render(
                "list_open_promises",
                &json!({"promises": [], "hasMore": false})
            ),
            "No open promises."
        );

        let today = render(
            "get_today",
            &json!({
                "date": "2026-01-02", "today": [thread_json()], "todayTotal": 1,
                "openPromises": [promise], "dueTasks": [task_json("k1", "Open task", "open")],
                "hasMore": false,
            }),
        );
        assert!(today.contains("Today: 2026-01-02"), "{today}");
        assert!(today.contains("Today's mail:"), "{today}");
        assert!(today.contains("Open promises:"), "{today}");
        assert!(today.contains("Due tasks:"), "{today}");
        assert!(today.contains("Hello world"), "{today}");
        assert!(today.contains("I will send it Friday."), "{today}");
        assert!(today.contains("[ ] Open task"), "{today}");

        let empty_today = render(
            "get_today",
            &json!({"date": "2026-01-02", "today": [], "todayTotal": 0,
                    "openPromises": [], "dueTasks": [], "hasMore": false}),
        );
        assert!(empty_today.contains("Today's mail:"), "{empty_today}");
        assert!(empty_today.contains("None"), "{empty_today}");
    }

    fn note_json() -> Value {
        json!({
            "id": "n1", "title": "Trip ideas", "body": "Places to go.",
            "truncated": false, "dailyDate": "2026-01-02",
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-02T10:00:00Z",
            "starred": true,
        })
    }

    #[test]
    fn notes_cover_list_search_detail_daily_and_add() {
        let list = render(
            "list_notes",
            &json!({
                "notes": [{"id": "n1", "title": "Trip ideas", "dailyDate": "2026-01-02",
                           "preview": "Places to go.", "updatedAt": "2026-01-02T10:00:00Z",
                           "starred": true}],
                "dailyDates": [], "hasMore": true,
            }),
        );
        assert!(list.contains("Trip ideas"), "{list}");
        assert!(list.contains("Places to go."), "{list}");
        assert!(list.contains("More notes available"), "{list}");

        let daily_only = render(
            "list_notes",
            &json!({"notes": [], "dailyDates": ["2026-01-01", "2026-01-02"],
                    "hasMore": false}),
        );
        assert!(daily_only.contains("Daily notes:"), "{daily_only}");
        assert!(daily_only.contains("2026-01-01"), "{daily_only}");
        assert!(daily_only.contains("2026-01-02"), "{daily_only}");

        assert_eq!(
            render(
                "list_notes",
                &json!({"notes": [], "dailyDates": [], "hasMore": false})
            ),
            "No notes found."
        );

        let search = render(
            "search_notes",
            &json!({"notes": [{"id": "n1", "title": "Trip ideas",
                                "dailyDate": null, "matchSnippet": "…places…",
                                "starred": false}], "hasMore": false}),
        );
        assert!(search.contains("Trip ideas"), "{search}");
        assert!(search.contains("places"), "{search}");
        assert_eq!(
            render("search_notes", &json!({"notes": [], "hasMore": false})),
            "No notes found."
        );

        for tool in [
            "get_note",
            "create_note",
            "update_note",
            "append_daily_note",
        ] {
            let text = render(tool, &json!({"note": note_json()}));
            assert!(text.contains("Trip ideas"), "{tool}: {text}");
            assert!(text.contains("Places to go."), "{tool}: {text}");
            assert!(text.contains("ID: n1"), "{tool}: {text}");
            assert!(text.contains("Daily date: 2026-01-02"), "{tool}: {text}");
        }

        assert_eq!(
            render("get_daily_note", &json!({"exists": false, "note": null})),
            "No daily note for this date."
        );
        let daily = render(
            "get_daily_note",
            &json!({"exists": true, "note": note_json()}),
        );
        assert!(daily.contains("Trip ideas"), "{daily}");

        let added = render(
            "add_to_note",
            &json!({"note": note_json(), "added": true, "createdNote": false}),
        );
        assert!(added.contains("Added to note n1"), "{added}");
        assert!(added.contains("Places to go."), "{added}");
        let created = render(
            "add_to_note",
            &json!({"note": note_json(), "added": true, "createdNote": true}),
        );
        assert!(created.contains("Created note n1"), "{created}");
    }

    fn event_json() -> Value {
        json!({
            "id": "cal:ev1", "seriesId": null, "uid": "u1",
            "accountId": "you@example.com", "calendarId": "primary",
            "title": "Design review", "start": "2026-01-02T09:00:00Z",
            "end": "2026-01-02T10:00:00Z", "allDay": false,
            "location": "Room 4", "description": "Review the plan.",
            "conferenceUrl": "https://meet.example.com/room",
            "attendees": ["alice@example.com", "bob@example.com"],
            "attendeeResponses": {}, "responseStatus": "accepted",
            "canRespond": true, "canEdit": true, "eventType": null,
        })
    }

    #[test]
    fn calendar_events_availability_and_writes() {
        let all_day = json!({
            "id": "cal:ev0", "accountId": "you@example.com", "calendarId": "primary",
            "title": "Holiday", "start": "2026-01-01", "end": "2026-01-02",
            "allDay": true, "location": null, "description": null,
            "conferenceUrl": null, "attendees": [], "attendeeResponses": {},
            "responseStatus": null, "canRespond": false, "canEdit": true,
            "eventType": null,
        });
        let text = render(
            "list_events",
            &json!({"events": [event_json(), all_day],
                    "errors": ["calendar unreachable"]}),
        );
        assert!(text.contains("2026-01-02 09:00"), "{text}");
        assert!(text.contains("Design review"), "{text}");
        assert!(text.contains("Room 4"), "{text}");
        assert!(text.contains("meet.example.com"), "{text}");
        assert!(text.contains("response: accepted"), "{text}");
        assert!(text.contains("2 attendees"), "{text}");
        assert!(text.contains("cal:ev1"), "{text}");
        assert!(text.contains("(all day)"), "{text}");
        assert!(text.contains("Holiday"), "{text}");
        let event_pos = text.find("Design review").unwrap_or(usize::MAX);
        let error_pos = text.find("Error: calendar unreachable").unwrap_or(0);
        assert!(error_pos > event_pos, "{text}");

        assert_eq!(
            render("list_events", &json!({"events": [], "errors": []})),
            "No events found."
        );

        let availability = render(
            "find_availability",
            &json!({
                "candidates": [{"start": "2026-01-02T13:00:00Z",
                                "end": "2026-01-02T14:00:00Z", "status": "free"}],
                "checkedCalendarCount": 1, "totalCalendarCount": 2,
                "uncheckedCalendars": ["work"], "errors": ["work calendar down"],
            }),
        );
        assert!(availability.contains("2026-01-02 13:00"), "{availability}");
        assert!(availability.contains("free"), "{availability}");
        assert!(
            availability.contains("Checked 1 of 2 calendars."),
            "{availability}"
        );
        assert!(
            availability.contains("Unchecked calendars: work"),
            "{availability}"
        );
        assert!(
            availability.contains("Error: work calendar down"),
            "{availability}"
        );
        assert!(render(
            "find_availability",
            &json!({"candidates": [], "checkedCalendarCount": 0,
                        "totalCalendarCount": 0, "uncheckedCalendars": [], "errors": []})
        )
        .contains("No availability found."));

        for tool in ["create_event", "update_event"] {
            let text = render(
                tool,
                &json!({"status": "created", "approvalId": null,
                        "proposalId": null, "event": event_json()}),
            );
            assert!(text.contains("Status: created"), "{tool}: {text}");
            assert!(text.contains("Design review"), "{tool}: {text}");
            assert!(text.contains("ID: cal:ev1"), "{tool}: {text}");
        }

        let responded = render("respond_to_event", &json!({"event": event_json()}));
        assert!(responded.contains("Response: accepted"), "{responded}");
        assert_eq!(responded.matches("accepted").count(), 1, "{responded}");
        assert_eq!(responded.matches("cal:ev1").count(), 1, "{responded}");
        assert_eq!(responded.matches("Room 4").count(), 1, "{responded}");
        assert!(responded.contains("Attendees (2)"), "{responded}");
        assert!(responded.contains("Review the plan."), "{responded}");
    }

    #[test]
    fn contacts_search_timeline_and_keep_in_touch() {
        let text = render(
            "search_contacts",
            &json!({
                "contacts": [{"id": "c1", "displayName": "Alice A",
                              "addresses": ["alice@example.com"], "company": "Example",
                              "role": "PM", "favorite": true}],
                "groups": [{"id": "g1", "name": "Team", "memberCount": 4}],
            }),
        );
        assert!(text.contains("Alice A"), "{text}");
        assert!(text.contains("alice@example.com"), "{text}");
        assert!(text.contains("Groups:"), "{text}");
        assert!(text.contains("Team"), "{text}");
        assert!(text.contains("4 members"), "{text}");
        assert_eq!(
            render("search_contacts", &json!({"contacts": [], "groups": []})),
            "No contacts found."
        );

        let timeline = render(
            "get_contact_timeline",
            &json!({"items": [{"threadId": "t1", "accountId": "you@example.com",
                                "contactEmail": "alice@example.com", "subject": "Hi",
                                "snippet": "hello there", "sentAt": "2026-01-02T15:04:05Z",
                                "labels": ["inbox"]}], "hasMore": true}),
        );
        assert!(timeline.contains("Hi"), "{timeline}");
        assert!(timeline.contains("hello there"), "{timeline}");
        assert!(timeline.contains("t1"), "{timeline}");
        assert!(
            timeline.contains("More timeline items available"),
            "{timeline}"
        );
        assert_eq!(
            render(
                "get_contact_timeline",
                &json!({"items": [], "hasMore": false})
            ),
            "No timeline items found."
        );

        let keep = render(
            "list_keep_in_touch",
            &json!({"contacts": [{
                "id": "c1", "displayName": "Alice A", "role": "PM", "company": "Example",
                "phone": null, "location": null, "bio": null, "notes": null,
                "links": [], "favorite": false, "addresses": ["alice@example.com"],
                "sentCount": 3, "receivedCount": 4, "lastInteractedAt": "2026-01-01T00:00:00Z",
                "birthday": "1990-05-06",
                "keepInTouch": {"intervalDays": 30, "startedAt": null,
                                "snoozedUntil": null, "snoozedAt": null, "lastTouchAt": null},
                "keepInTouchDueAt": "2026-02-01T09:00:00Z", "timeZone": null,
            }], "hasMore": false}),
        );
        assert!(keep.contains("Alice A"), "{keep}");
        assert!(keep.contains("due 2026-02-01 09:00"), "{keep}");
        assert!(keep.contains("birthday 1990-05-06"), "{keep}");
        assert_eq!(
            render(
                "list_keep_in_touch",
                &json!({"contacts": [], "hasMore": false})
            ),
            "No keep-in-touch contacts found."
        );
    }

    #[test]
    fn meetings_recordings_transcript_context_and_follow_through() {
        let text = render(
            "list_recordings",
            &json!({"recordings": [
                {"id": "r1", "eventRef": null, "title": "Weekly sync",
                 "startedAt": "2026-01-02T09:00:00Z", "endedAt": "2026-01-02T09:12:00Z",
                 "durationMs": 125000, "state": "completed", "hasRecap": true},
                {"id": "r2", "eventRef": null, "title": "Short call",
                 "startedAt": "2026-01-02T10:00:00Z", "endedAt": null,
                 "durationMs": 45000, "state": "processing", "hasRecap": false},
            ], "hasMore": true}),
        );
        assert!(text.contains("Weekly sync"), "{text}");
        assert!(text.contains("2m 5s"), "{text}");
        assert!(text.contains("0m 45s"), "{text}");
        assert!(text.contains("[recap]"), "{text}");
        assert!(text.contains("state: completed"), "{text}");
        assert!(text.contains("state: processing"), "{text}");
        assert!(text.contains("r1"), "{text}");
        assert!(text.contains("More recordings available"), "{text}");
        assert_eq!(
            render(
                "list_recordings",
                &json!({"recordings": [], "hasMore": false})
            ),
            "No recordings found."
        );
        assert_eq!(format_duration_ms(0), "0m 0s");
        assert_eq!(format_duration_ms(-5), "0m 0s");
        assert_eq!(format_mm_ss(5000), "00:05");
        assert_eq!(format_mm_ss(65_000), "01:05");

        let transcript = render(
            "get_recording_transcript",
            &json!({
                "recordingId": "r1", "title": "Weekly sync",
                "startedAt": "2026-01-02T09:00:00Z", "speakerLabels": true,
                "lines": [
                    {"startMs": 0, "endMs": 4000, "speaker": "you",
                     "speakerLabel": "You", "text": "Welcome everyone."},
                    {"startMs": 5000, "endMs": 9000, "speaker": "others",
                     "speakerLabel": "Alice", "text": "Thanks for coming."},
                ],
                "totalLines": 40, "hasMore": true, "nextOffset": 2, "truncated": false,
            }),
        );
        assert!(
            transcript.contains("[00:00] You: Welcome everyone."),
            "{transcript}"
        );
        assert!(
            transcript.contains("[00:05] Alice: Thanks for coming."),
            "{transcript}"
        );
        assert!(transcript.contains("Total lines: 40"), "{transcript}");
        assert!(transcript.contains("raise --offset to 2"), "{transcript}");
        assert!(render(
            "get_recording_transcript",
            &json!({"recordingId": "r1", "lines": [], "hasMore": false})
        )
        .contains("No transcript lines found."));

        let section = |items: Value| json!({"status": "complete", "items": items, "omitted": 0, "message": null});
        let context = render(
            "get_meeting_context",
            &json!({
                "reference": {"account": "you@example.com", "calendar": "primary",
                              "eventId": "ev1", "series": null},
                "event": event_json(),
                "mailScope": ["you@example.com"],
                "thisMeeting": section(json!([{"noteId": "n1", "title": "Sync notes",
                                          "dailyDate": null, "revision": "1",
                                          "kind": "daily", "text": "Discussed roadmap.",
                                          "truncated": true, "start": 0, "end": 10}])),
                "previousMeetings": section(json!([{"reference": {"account": "you@example.com",
                                                                   "calendar": "primary",
                                                                   "eventId": "ev0", "series": null},
                                                    "start": "2025-12-26T09:00:00Z", "date": null,
                                                    "sources": [{"noteId": "n0", "title": "Prev notes",
                                                                 "dailyDate": null, "revision": "1",
                                                                 "kind": "daily", "text": "Agreed scope.",
                                                                 "truncated": false, "start": 0, "end": 10}]}])),
                "seriesNotes": section(json!([])),
                "relatedNotes": section(json!([])),
                "conversations": section(json!([{"threadId": "t1", "accountId": "you@example.com",
                                            "subject": "Roadmap thread",
                                            "lastMessageAt": "2026-01-01T00:00:00Z",
                                            "reason": "attendee", "attendees": [],
                                            "related": true, "snippet": "roadmap draft",
                                            "unread": true}])),
                "commitments": section(json!([{"id": "k1", "title": "Ship plan", "status": "open",
                                          "kind": "action", "noteId": null, "threadId": null,
                                          "accountId": null, "origin": "meeting",
                                          "candidate": false}])),
                "promises": section(json!([{"messageId": "m9", "threadId": "t9",
                                            "accountId": "you@example.com",
                                            "subject": "Send slides",
                                            "recipients": ["alice@example.com"],
                                            "excerpt": "I will send the deck Friday.",
                                            "sentAt": "2026-01-01T12:00:00Z"}])),
                "files": section(json!([{"source": "mail", "accountId": null, "threadId": "t1",
                                    "messageId": "m1", "noteId": null, "attachmentId": "a1",
                                    "filename": "plan.pdf", "mimeType": "application/pdf",
                                    "size": 99, "sentAt": "2026-01-01T00:00:00Z",
                                    "starred": false, "contextLabel": "attachment"}])),
                "followThrough": section(json!([])),
            }),
        );
        assert!(context.contains("Design review"), "{context}");
        assert!(context.contains("This meeting:"), "{context}");
        assert!(context.contains("Sync notes"), "{context}");
        assert!(context.contains("Discussed roadmap."), "{context}");
        assert!(context.contains("(truncated)"), "{context}");
        assert!(context.contains("Prev notes: Agreed scope."), "{context}");
        assert!(context.contains("Roadmap thread"), "{context}");
        assert!(context.contains("[U]"), "{context}");
        assert!(context.contains("Ship plan"), "{context}");
        assert!(context.contains("Send slides"), "{context}");
        assert!(
            context.contains("I will send the deck Friday."),
            "{context}"
        );
        assert!(context.contains("Files:"), "{context}");
        assert!(context.contains("plan.pdf"), "{context}");

        let saved = render(
            "save_meeting_follow_through",
            &json!({"operationId": "op1", "noteId": "n1",
                    "noteUpdatedAt": "2026-01-02T11:00:00Z",
                    "section": "## Follow-through\n- Ship it",
                    "taskIds": ["k1"], "checklistIds": ["c1"],
                    "waitingTaskIds": [], "attachmentId": "a9", "replayed": true}),
        );
        assert!(
            saved.contains("Saved follow-through to note n1."),
            "{saved}"
        );
        assert!(saved.contains("Replayed: yes"), "{saved}");
        assert!(saved.contains("Task IDs: k1"), "{saved}");
        assert!(saved.contains("Ship it"), "{saved}");
    }

    #[test]
    fn malformed_shapes_fall_back_to_generic_json_without_panicking() {
        let cases: &[(&str, Value)] = &[
            ("list_threads", json!({"threads": "nope", "bogus": 1})),
            ("search_threads", json!({"bogus": 1})),
            ("get_thread", json!({"bogus": 1})),
            ("get_message", json!({"bogus": 1})),
            ("get_attachment_text", json!({"bogus": 1})),
            ("list_labels", json!({"labels": {}})),
            ("list_splits", json!({"bogus": 1})),
            ("update_threads", json!({"updated": [1, 2], "bogus": 1})),
            ("trash_threads", json!({"bogus": 1})),
            ("snooze_threads", json!({"bogus": 1})),
            ("unsnooze_threads", json!({"bogus": 1})),
            ("get_message_trust", json!({"bogus": 1})),
            ("get_sender_history", json!({"bogus": 1})),
            ("list_drafts", json!({"drafts": {}})),
            ("get_draft", json!({"bogus": 1})),
            ("create_draft", json!({"draft": "nope"})),
            ("update_draft", json!({"bogus": 1})),
            ("discard_draft", json!({"bogus": 1})),
            ("send_draft", json!({"bogus": 1})),
            ("get_send_status", json!({"bogus": 1})),
            ("cancel_send", json!({"bogus": 1})),
            ("list_snippets", json!({"bogus": 1})),
            ("list_tasks", json!({"tasks": 42})),
            ("create_task", json!({"task": "nope"})),
            ("update_task", json!({"bogus": 1})),
            ("list_open_promises", json!({"bogus": 1})),
            ("get_today", json!({"bogus": 1})),
            ("list_notes", json!({"notes": {}})),
            ("search_notes", json!({"bogus": 1})),
            ("get_note", json!({"bogus": 1})),
            ("create_note", json!({"bogus": 1})),
            ("update_note", json!({"bogus": 1})),
            ("append_daily_note", json!({"bogus": 1})),
            ("add_to_note", json!({"bogus": 1})),
            ("get_daily_note", json!({"bogus": 1})),
            ("list_events", json!({"events": "nope"})),
            ("find_availability", json!({"bogus": 1})),
            ("create_event", json!({"bogus": 1})),
            ("update_event", json!({"bogus": 1})),
            ("respond_to_event", json!({"bogus": 1})),
            ("search_contacts", json!({"bogus": 1})),
            ("get_contact_timeline", json!({"bogus": 1})),
            ("list_keep_in_touch", json!({"bogus": 1})),
            ("list_recordings", json!({"recordings": "nope"})),
            ("get_recording_transcript", json!({"bogus": 1})),
            ("get_meeting_context", json!({"bogus": 1})),
            ("save_meeting_follow_through", json!({"bogus": 1})),
            ("list_threads", Value::Null),
            ("list_events", json!([1, 2, 3])),
            ("get_today", json!("just a string")),
            (
                "get_today",
                json!({"today": "oops", "openPromises": 5, "dueTasks": {}}),
            ),
            (
                "get_message_trust",
                json!({"available": "yes", "trust": {}}),
            ),
            (
                "get_message_trust",
                json!({"available": true, "trust": "bad"}),
            ),
            ("get_attachment_text", json!({"text": 123})),
            ("list_tasks", json!(42)),
        ];
        for (tool, data) in cases {
            let text = render(tool, data);
            let generic = crate::cli::format::render_generic_text(data);
            assert_eq!(text, generic, "{tool} must fall back to generic JSON");
        }

        // Malformed entries inside a valid list are skipped, valid
        // entries still render.
        let mixed = render(
            "list_threads",
            &json!({"threads": [42, null, "oops", thread_json()], "hasMore": false}),
        );
        assert!(mixed.contains("Hello world"), "{mixed}");
        assert!(mixed.contains("t1"), "{mixed}");
    }

    #[test]
    fn truncation_is_char_safe_for_multibyte_text() {
        let long_subject: String = "☀".repeat(200);
        let long_snippet: String = "é".repeat(200);
        let text = render(
            "list_threads",
            &json!({"threads": [{
                "id": "t1", "subject": long_subject, "snippet": long_snippet,
                "participants": ["é".repeat(100)],
                "lastMessageAt": "2026-01-02T15:04:05Z",
                "unread": true, "starred": false, "archived": false,
                "labels": [], "snoozedUntil": null,
            }], "hasMore": false}),
        );
        assert!(text.contains("..."), "{text}");
        // Subjects and snippets truncate at 120 chars + the marker,
        // which proves no byte-index split produced invalid UTF-8.
        assert_eq!(text.matches('☀').count(), 120, "{text}");
        let snippet_line = text
            .lines()
            .find(|line| line.starts_with("  ") && line.contains('é'))
            .unwrap_or_default();
        assert_eq!(snippet_line.matches('é').count(), 120, "{snippet_line}");
        assert!(snippet_line.ends_with("..."), "{snippet_line}");

        // Truncation helpers themselves never split a sequence.
        assert_eq!(truncate("éééé", 2), "éé...");
        assert_eq!(truncate("éé", 5), "éé");
        assert_eq!(compact_datetime("2026-01-02T15:04:05Z"), "2026-01-02 15:04");
        assert_eq!(compact_datetime("2026-01-02"), "2026-01-02");
        assert_eq!(compact_date("2026-01-02T15:04:05Z"), "2026-01-02");
    }

    #[test]
    fn json_and_compact_modes_leave_domain_output_untouched() {
        let value = json!({"threads": [thread_json()], "hasMore": true});
        let text = render("list_threads", &value);
        assert!(text.contains("Hello world"), "{text}");

        let globals = |json_flag: bool, compact: bool| GlobalOptions {
            json: json_flag,
            compact,
            ..Default::default()
        };
        // Pretty JSON.
        let mut out: Vec<u8> = Vec::new();
        crate::cli::format::write_output(&mut out, &globals(true, false), &value, &text).unwrap();
        let parsed: Value =
            serde_json::from_slice(&out).unwrap_or_else(|_| panic!("pretty JSON: {out:?}"));
        assert_eq!(parsed, value);
        // Compact (with or without --json) is one line of raw JSON.
        for flags in [globals(true, true), globals(false, true)] {
            let mut out: Vec<u8> = Vec::new();
            crate::cli::format::write_output(&mut out, &flags, &value, &text).unwrap();
            let rendered = String::from_utf8(out).unwrap();
            assert_eq!(rendered.trim().lines().count(), 1, "{rendered}");
            let parsed: Value = serde_json::from_str(rendered.trim()).unwrap();
            assert_eq!(parsed, value);
            assert!(!rendered.contains("Hello world —"), "{rendered}");
        }
        // Plain mode uses the human text, not JSON.
        let mut out: Vec<u8> = Vec::new();
        crate::cli::format::write_output(&mut out, &globals(false, false), &value, &text).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), format!("{text}\n"));
    }
}
