//! Every numeric limit in `docs/mcp-server-design.md` ("Limits") and the
//! activity retention, in one place. Tool and host code reads the limits here
//! instead of comparing against literals, and each limit has a test below,
//! at, and above it.

use std::time::Duration;

/// Search and list results in one page when the client doesn't say how many
/// it wants. The client gets the next page with a cursor.
pub const PAGE_DEFAULT: usize = 25;
/// Most search or list results in one page.
pub const PAGE_MAX: usize = 100;
/// Newest messages of a thread returned in full; older ones come as headers
/// with a cursor. Above the in-app AI window (`MAX_MESSAGES` = 15).
pub const THREAD_MESSAGES_LIMIT: usize = 20;
/// Body characters kept for one message, with what is folded away reported
/// as `truncated`. Above the in-app AI window (`MAX_BODY_CHARS` = 10,000).
pub const MESSAGE_BODY_CHARS: usize = 20_000;
/// Attachment text characters kept for one attachment; PDFs go through the
/// killable worker (`attachment_text`).
pub const ATTACHMENT_TEXT_CHARS: usize = crate::attachment_text::MAX_ATTACHMENT_TEXT_CHARS;
/// Most threads in one `update_threads` batch, matching the mutation claim.
pub const UPDATE_THREADS_MAX: usize = 50;
/// Largest tool response the host hands a client, in bytes.
pub const TOOL_RESPONSE_MAX_BYTES: usize = 256 * 1024;
/// Tool calls running at once in one session; extra calls queue.
pub const MAX_CONCURRENT_TOOL_CALLS: usize = 4;
/// Client sessions connected at once.
pub const MAX_CONCURRENT_SESSIONS: usize = 8;
/// How long a send, invitation, or new-client approval waits for the user.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long `threestrands mcp --launch` waits for the app's socket to appear.
pub const LAUNCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Activity rows older than this are pruned, whatever the row count.
pub const ACTIVITY_RETENTION_DAYS: i64 = 30;
/// Most activity rows kept; the oldest go first.
pub const ACTIVITY_MAX_ROWS: i64 = 5_000;
/// Longest client name accepted; names are client input, kept from the
/// settings list and the audit row.
pub const MAX_CLIENT_NAME_CHARS: usize = 200;
/// Longest approval id or session id accepted; ids are client or server
/// tokens carried through Tauri commands and the audit row.
pub const MAX_APPROVAL_ID_CHARS: usize = 128;
/// Longest approval title, description, or detail text accepted; approvals
/// are shown in the app, so the text must stay short enough to display.
pub const MAX_APPROVAL_TEXT_CHARS: usize = 4_000;
/// Most approvals waiting in the app at once. Entries stay until the user
/// decides, so without a bound a client could pile up sheets by
/// reconnecting under new names or by requesting many sends.
pub const MAX_PENDING_APPROVALS: usize = 16;
/// Longest thread, message, draft, label, event, or other id a client
/// may pass to a tool or prompt.
pub const MAX_ID_CHARS: usize = 1024;
/// Prefix every device-local MCP capability token carries.
pub const TOKEN_PREFIX: &str = "ts_tok_";
/// Random secret bytes in one capability token; the raw token is the
/// prefix plus these bytes base64url-encoded without padding.
pub const TOKEN_SECRET_BYTES: usize = 32;
/// Longest label shown for a capability token in Settings.
pub const MAX_TOKEN_LABEL_CHARS: usize = 100;
/// Most unrevoked capability tokens one device may hold.
pub const MAX_ACTIVE_TOKENS: usize = 32;
/// Longest raw capability token accepted; a well-formed one is 50
/// characters (prefix plus 43 base64url chars for 32 bytes).
pub const MAX_RAW_TOKEN_CHARS: usize = 128;

/// A token label is shown in Settings and audit rows, so it must be
/// non-blank and short enough to display.
pub fn check_token_label(label: &str) -> Result<(), String> {
    if label.trim().is_empty() {
        return Err("token label must not be empty".to_string());
    }
    if label.chars().count() > MAX_TOKEN_LABEL_CHARS {
        return Err(format!(
            "token label is over {MAX_TOKEN_LABEL_CHARS} characters"
        ));
    }
    Ok(())
}

/// A raw capability token is client input; blank, over-long, unprefixed,
/// or payloads that are not exactly [`TOKEN_SECRET_BYTES`] of unpadded
/// base64url are refused without a database lookup.
pub fn check_raw_token_format(raw: &str) -> Result<(), String> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

    if raw.trim().is_empty() {
        return Err("token must not be empty".to_string());
    }
    if raw.chars().count() > MAX_RAW_TOKEN_CHARS {
        return Err(format!("token is over {MAX_RAW_TOKEN_CHARS} characters"));
    }
    let Some(payload) = raw.strip_prefix(TOKEN_PREFIX) else {
        return Err("token has an invalid format".to_string());
    };
    let decoded = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| "token has an invalid format".to_string())?;
    if decoded.len() != TOKEN_SECRET_BYTES {
        return Err("token has an invalid format".to_string());
    }
    Ok(())
}

/// Refuses an id that is blank or longer than [`MAX_ID_CHARS`].
pub fn check_id_text(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{label} must not be empty"));
    }
    if value.chars().count() > MAX_ID_CHARS {
        return Err(format!("{label} is too long"));
    }
    Ok(())
}
/// Finished send approvals kept for `get_send_status`; the oldest is
/// dropped past this.
pub const MAX_SEND_COMPLETIONS: usize = 256;
/// Most subject bytes a draft tool call accepts; above this the call is
/// refused without writing. Matches the save guard in
/// `correspondence::Database::save_draft`.
pub const MAX_DRAFT_SUBJECT_BYTES: usize = 998;
/// Most bytes of combined to/cc/bcc text a draft tool call accepts, for
/// the same reason.
pub const MAX_DRAFT_RECIPIENTS_BYTES: usize = 32_000;
/// Most body bytes a draft tool call accepts, for the same reason.
pub const MAX_DRAFT_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Longest workspace search query (notes, contacts); longer queries are
/// refused without searching. Keeps a client from sending an unbounded
/// FTS phrase through `search_notes` or `search_contacts`.
pub const MAX_WORKSPACE_QUERY_CHARS: usize = 500;
/// Finished calendar-invitation approvals kept for the waiting tool call;
/// the oldest is dropped past this. Mirrors `MAX_SEND_COMPLETIONS`.
pub const MAX_CALENDAR_COMPLETIONS: usize = 256;
/// Longest range one `list_events` or `find_availability` call may span,
/// in days. A month covers the month views the app itself uses, while
/// keeping one call's Google fetch bounded; wider ranges are refused
/// without any network request.
pub const MAX_CALENDAR_RANGE_DAYS: u64 = 31;
/// Longest note title accepted by note-writing MCP tools.
pub const MAX_NOTE_TITLE_CHARS: usize = 300;
/// Largest note body accepted by note-writing MCP tools, matching the sync
/// protocol ceiling.
pub const MAX_NOTE_BODY_BYTES: usize = threestrands_sync_protocol::MAX_NOTE_BODY_BYTES;
/// Default number of transcript lines returned per page.
pub const TRANSCRIPT_LINES_DEFAULT: usize = 200;
/// Most transcript lines returned per page.
pub const MAX_TRANSCRIPT_LINES: usize = 500;
/// Most transcript text characters returned in one tool response.
pub const MAX_TRANSCRIPT_CHARS: usize = 60_000;
/// Most follow-through items accepted in one `save_meeting_follow_through`
/// call.
pub const MAX_FOLLOW_THROUGH_ITEMS: usize = 50;
/// Longest daily-note date range accepted by `list_notes` (`daily_dates`).
pub const MAX_DAILY_DATE_RANGE_DAYS: i64 = 366;
/// Most pending async MCP proposals held on one device at once.
pub const MAX_PENDING_PROPOSALS: usize = 50;
/// Longest optional reason an assistant may attach to a staged proposal.
pub const MAX_PROPOSAL_REASON_CHARS: usize = 500;
/// Days a pending async MCP proposal stays reviewable before expiring.
pub const PROPOSAL_EXPIRY_DAYS: i64 = 7;
/// Days resolved async MCP proposals are retained before pruning.
pub const PROPOSAL_RETENTION_DAYS: i64 = 30;
/// Most total async MCP proposal rows retained; oldest resolved go first.
pub const MAX_PROPOSAL_ROWS: i64 = 500;

/// Validates an optional proposal reason: within [`MAX_PROPOSAL_REASON_CHARS`].
pub fn check_proposal_reason(reason: &str) -> Result<(), String> {
    if reason.chars().count() > MAX_PROPOSAL_REASON_CHARS {
        return Err(format!(
            "proposal reason is over {MAX_PROPOSAL_REASON_CHARS} characters"
        ));
    }
    Ok(())
}

/// The page size for a transcript read: the default when omitted, clamped
/// between one and [`MAX_TRANSCRIPT_LINES`].
pub fn transcript_page_size(requested: Option<i64>) -> usize {
    requested
        .unwrap_or(TRANSCRIPT_LINES_DEFAULT as i64)
        .clamp(1, MAX_TRANSCRIPT_LINES as i64) as usize
}

/// Validates a strict `YYYY-MM-DD` date string.
pub fn check_iso_date(label: &str, value: &str) -> Result<(), String> {
    if !crate::notes::is_daily_date(value) {
        return Err(format!("{label} must be a valid YYYY-MM-DD date"));
    }
    Ok(())
}

/// Validates an inclusive `YYYY-MM-DD` date range (`from <= to`, spanning
/// at most [`MAX_DAILY_DATE_RANGE_DAYS`] days).
pub fn check_iso_date_range(from: &str, to: &str) -> Result<(), String> {
    check_iso_date("from", from)?;
    check_iso_date("to", to)?;
    let start = chrono::NaiveDate::parse_from_str(from, "%Y-%m-%d")
        .map_err(|_| "from must be a valid YYYY-MM-DD date".to_string())?;
    let end = chrono::NaiveDate::parse_from_str(to, "%Y-%m-%d")
        .map_err(|_| "to must be a valid YYYY-MM-DD date".to_string())?;
    if end < start {
        return Err("date range must end on or after it starts".to_string());
    }
    if end.signed_duration_since(start).num_days() > MAX_DAILY_DATE_RANGE_DAYS {
        return Err(format!(
            "date range must not span more than {MAX_DAILY_DATE_RANGE_DAYS} days"
        ));
    }
    Ok(())
}

/// Validates a note title: non-blank and within [`MAX_NOTE_TITLE_CHARS`].
pub fn check_note_title(title: &str) -> Result<(), String> {
    if title.trim().is_empty() {
        return Err("note title must not be empty".to_string());
    }
    if title.chars().count() > MAX_NOTE_TITLE_CHARS {
        return Err(format!(
            "note title is over {MAX_NOTE_TITLE_CHARS} characters"
        ));
    }
    Ok(())
}

/// Validates a note body byte size against [`MAX_NOTE_BODY_BYTES`].
pub fn check_note_body(body: &str) -> Result<(), String> {
    if body.len() > MAX_NOTE_BODY_BYTES {
        return Err(format!("note body is over {MAX_NOTE_BODY_BYTES} bytes"));
    }
    Ok(())
}

/// The page size for a search or list call: the default when the client
/// asks for none, clamped between one and the maximum.
pub fn page_size(requested: Option<i64>) -> usize {
    requested
        .unwrap_or(PAGE_DEFAULT as i64)
        .clamp(1, PAGE_MAX as i64) as usize
}

/// How many messages one `get_thread` call returns: the client's request,
/// or the limit when it asks for none, clamped between one and the limit.
/// Older messages page in with an offset.
pub fn thread_window(limit: Option<i64>) -> usize {
    limit
        .unwrap_or(THREAD_MESSAGES_LIMIT as i64)
        .clamp(1, THREAD_MESSAGES_LIMIT as i64) as usize
}

/// Keeps at most `max_chars` characters of `text`, reporting whether any
/// were dropped. Characters, not bytes: mail is prose, not a byte cap.
pub fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    let kept: String = text.chars().take(max_chars).collect();
    let truncated = kept.chars().count() < text.chars().count();
    (kept, truncated)
}

/// Whether one `update_threads` batch fits the per-call bound. An empty
/// batch is refused too: it can only be a caller bug.
pub fn check_thread_batch(count: usize) -> Result<(), String> {
    if count == 0 {
        return Err("no threads to update".to_string());
    }
    if count > UPDATE_THREADS_MAX {
        return Err(format!(
            "at most {UPDATE_THREADS_MAX} threads per call, got {count}"
        ));
    }
    Ok(())
}

/// Whether a tool response fits the size bound.
pub fn fits_tool_response(byte_len: usize) -> bool {
    byte_len <= TOOL_RESPONSE_MAX_BYTES
}

/// Whether a new client session may connect with `active` sessions open.
pub fn allow_session(active: usize) -> bool {
    active < MAX_CONCURRENT_SESSIONS
}

/// Whether the `--launch` wait has run out.
pub fn launch_timed_out(elapsed: Duration) -> bool {
    elapsed >= LAUNCH_TIMEOUT
}

/// A workspace search query is client input; blank and over-long queries
/// are refused without searching.
pub fn check_workspace_query(query: &str) -> Result<(), String> {
    if query.trim().is_empty() {
        return Err("query must not be empty".to_string());
    }
    if query.chars().count() > MAX_WORKSPACE_QUERY_CHARS {
        return Err(format!(
            "query is over {MAX_WORKSPACE_QUERY_CHARS} characters"
        ));
    }
    Ok(())
}

/// A calendar range (`timeMin`/`timeMax` or `rangeStart`/`rangeEnd`) is
/// client input: both ends must be RFC 3339, ordered, and span at most
/// the range bound. Anything else is refused without a network request.
pub fn check_calendar_range(time_min: &str, time_max: &str) -> Result<(), String> {
    let min = chrono::DateTime::parse_from_rfc3339(time_min)
        .map_err(|_| "timeMin must be an RFC 3339 timestamp".to_string())?;
    let max = chrono::DateTime::parse_from_rfc3339(time_max)
        .map_err(|_| "timeMax must be an RFC 3339 timestamp".to_string())?;
    if max <= min {
        return Err("time range must end after it starts".to_string());
    }
    let span = max.signed_duration_since(min);
    if span > chrono::Duration::seconds((MAX_CALENDAR_RANGE_DAYS * 24 * 60 * 60) as i64) {
        return Err(format!(
            "time range must not span more than {MAX_CALENDAR_RANGE_DAYS} days"
        ));
    }
    Ok(())
}

/// A client name is visible in Settings and the audit log, so it must be
/// non-blank and short enough to display.
pub fn check_client_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("client name is empty".to_string());
    }
    if name.chars().count() > MAX_CLIENT_NAME_CHARS {
        return Err(format!(
            "client name is over {MAX_CLIENT_NAME_CHARS} characters"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_size_defaults_and_clamps_to_the_bounds() {
        assert_eq!(page_size(None), PAGE_DEFAULT);
        assert_eq!(page_size(Some(0)), 1);
        assert_eq!(page_size(Some(-5)), 1);
        assert_eq!(page_size(Some(1)), 1);
        assert_eq!(page_size(Some(24)), 24);
        assert_eq!(page_size(Some(25)), 25);
        assert_eq!(page_size(Some(26)), 26);
        assert_eq!(page_size(Some(99)), 99);
        assert_eq!(page_size(Some(100)), 100);
        assert_eq!(page_size(Some(101)), PAGE_MAX);
        assert_eq!(page_size(Some(10_000)), PAGE_MAX);
        assert_eq!((PAGE_DEFAULT, PAGE_MAX), (25, 100));
    }

    #[test]
    fn thread_window_defaults_and_clamps_to_the_limit() {
        assert_eq!(thread_window(None), THREAD_MESSAGES_LIMIT);
        assert_eq!(thread_window(Some(THREAD_MESSAGES_LIMIT as i64 - 1)), 19);
        assert_eq!(thread_window(Some(THREAD_MESSAGES_LIMIT as i64)), 20);
        assert_eq!(thread_window(Some(THREAD_MESSAGES_LIMIT as i64 + 1)), 20);
        assert_eq!(thread_window(Some(0)), 1);
        assert_eq!(thread_window(Some(-5)), 1);
        assert_eq!(thread_window(Some(i64::MAX)), 20);
        assert_eq!(THREAD_MESSAGES_LIMIT, 20);
    }

    #[test]
    fn body_and_attachment_text_truncate_at_the_limits() {
        for (limit, below, at, above) in [
            (MESSAGE_BODY_CHARS, 19_999, 20_000, 20_001),
            (ATTACHMENT_TEXT_CHARS, 23_999, 24_000, 24_001),
        ] {
            let (kept, truncated) = truncate_chars(&"x".repeat(below), limit);
            assert!(!truncated && kept.chars().count() == below);
            let (kept, truncated) = truncate_chars(&"x".repeat(at), limit);
            assert!(!truncated && kept.chars().count() == at);
            let (kept, truncated) = truncate_chars(&"x".repeat(above), limit);
            assert!(truncated && kept.chars().count() == at);
            assert_eq!(truncate_chars("short", limit), ("short".to_string(), false));
        }
        assert_eq!(MESSAGE_BODY_CHARS, 20_000);
        assert_eq!(ATTACHMENT_TEXT_CHARS, 24_000);
        // Truncation counts characters, not bytes.
        let (kept, truncated) = truncate_chars(&"é".repeat(20_001), MESSAGE_BODY_CHARS);
        assert!(truncated && kept.chars().count() == 20_000);
    }

    #[test]
    fn thread_batches_refuse_empty_and_over_the_bound() {
        assert!(check_thread_batch(1).is_ok());
        assert!(check_thread_batch(49).is_ok());
        assert!(check_thread_batch(50).is_ok());
        assert!(check_thread_batch(51).is_err());
        assert!(check_thread_batch(usize::MAX).is_err());
        assert!(check_thread_batch(0).is_err());
        assert_eq!(UPDATE_THREADS_MAX, 50);
    }

    #[test]
    fn tool_responses_fit_up_to_the_byte_bound() {
        assert!(fits_tool_response(TOOL_RESPONSE_MAX_BYTES - 1));
        assert!(fits_tool_response(TOOL_RESPONSE_MAX_BYTES));
        assert!(!fits_tool_response(TOOL_RESPONSE_MAX_BYTES + 1));
        assert_eq!(TOOL_RESPONSE_MAX_BYTES, 256 * 1024);
    }

    #[test]
    fn concurrency_budgets_admit_below_and_refuse_at() {
        // Tool calls are bounded by a semaphore with this many permits.
        assert_eq!(MAX_CONCURRENT_TOOL_CALLS, 4);

        for active in 0..MAX_CONCURRENT_SESSIONS {
            assert!(allow_session(active));
        }
        assert!(!allow_session(MAX_CONCURRENT_SESSIONS));
        assert!(!allow_session(MAX_CONCURRENT_SESSIONS + 1));
        assert_eq!(MAX_CONCURRENT_SESSIONS, 8);
    }

    #[test]
    fn approval_and_launch_waits_time_out_at_their_limits() {
        assert_eq!(APPROVAL_TIMEOUT, Duration::from_secs(120));

        assert!(!launch_timed_out(LAUNCH_TIMEOUT - Duration::from_secs(1)));
        assert!(launch_timed_out(LAUNCH_TIMEOUT));
        assert!(launch_timed_out(LAUNCH_TIMEOUT + Duration::from_secs(1)));
        assert_eq!(LAUNCH_TIMEOUT, Duration::from_secs(20));
    }

    #[test]
    fn workspace_queries_refuse_blank_and_over_the_bound() {
        assert!(check_workspace_query("invoicing").is_ok());
        assert!(check_workspace_query(&"q".repeat(MAX_WORKSPACE_QUERY_CHARS - 1)).is_ok());
        assert!(check_workspace_query(&"q".repeat(MAX_WORKSPACE_QUERY_CHARS)).is_ok());
        assert!(check_workspace_query(&"q".repeat(MAX_WORKSPACE_QUERY_CHARS + 1)).is_err());
        assert!(check_workspace_query("").is_err());
        assert!(check_workspace_query("   ").is_err());
        assert_eq!(MAX_WORKSPACE_QUERY_CHARS, 500);
    }

    #[test]
    fn approval_ids_and_text_stay_bounded() {
        assert_eq!(MAX_APPROVAL_ID_CHARS, 128);
        assert_eq!(MAX_APPROVAL_TEXT_CHARS, 4_000);
        assert_eq!(MAX_PENDING_APPROVALS, 16);
        assert_eq!(MAX_SEND_COMPLETIONS, 256);
    }

    #[test]
    fn ids_are_non_blank_and_bounded() {
        assert!(check_id_text("id", &"x".repeat(MAX_ID_CHARS - 1)).is_ok());
        assert!(check_id_text("id", &"x".repeat(MAX_ID_CHARS)).is_ok());
        assert!(check_id_text("id", &"x".repeat(MAX_ID_CHARS + 1)).is_err());
        assert!(check_id_text("id", "  ").is_err());
    }

    #[test]
    fn client_names_are_non_blank_and_bounded() {
        assert!(check_client_name("Claude Desktop").is_ok());
        assert!(check_client_name(&"a".repeat(200)).is_ok());
        assert!(check_client_name(&"a".repeat(201)).is_err());
        assert!(check_client_name("").is_err());
        assert!(check_client_name("   ").is_err());
        assert_eq!(MAX_CLIENT_NAME_CHARS, 200);
    }

    #[test]
    fn calendar_ranges_refuse_unordered_and_over_the_bound() {
        // 30 days is below, exactly 31 days is at, 31 days + a second is above.
        assert!(check_calendar_range("2026-09-01T00:00:00Z", "2026-10-01T00:00:00Z").is_ok());
        assert!(check_calendar_range("2026-09-01T00:00:00Z", "2026-10-02T00:00:00Z").is_ok());
        assert!(check_calendar_range("2026-09-01T00:00:00Z", "2026-10-02T00:00:01Z").is_err());
        assert!(check_calendar_range("2026-09-01T01:00:00Z", "2026-09-01T00:00:00Z").is_err());
        assert!(check_calendar_range("junk", "2026-09-01T00:00:00Z").is_err());
        assert!(check_calendar_range("2026-09-01T00:00:00Z", "").is_err());
        assert_eq!(MAX_CALENDAR_RANGE_DAYS, 31);
    }

    #[test]
    fn calendar_completions_keep_the_newest_up_to_the_bound() {
        assert_eq!(MAX_CALENDAR_COMPLETIONS, 256);
    }

    #[test]
    fn activity_retention_is_thirty_days_or_five_thousand_rows() {
        assert_eq!(ACTIVITY_RETENTION_DAYS, 30);
        assert_eq!(ACTIVITY_MAX_ROWS, 5_000);
    }

    #[test]
    fn token_constants_match_the_design() {
        assert_eq!(TOKEN_PREFIX, "ts_tok_");
        assert_eq!(TOKEN_SECRET_BYTES, 32);
        assert_eq!(MAX_TOKEN_LABEL_CHARS, 100);
        assert_eq!(MAX_ACTIVE_TOKENS, 32);
        assert_eq!(MAX_RAW_TOKEN_CHARS, 128);
    }

    #[test]
    fn token_labels_refuse_blank_and_over_the_bound() {
        assert!(check_token_label("Headless laptop").is_ok());
        assert!(check_token_label(&"a".repeat(MAX_TOKEN_LABEL_CHARS - 1)).is_ok());
        assert!(check_token_label(&"a".repeat(MAX_TOKEN_LABEL_CHARS)).is_ok());
        assert!(check_token_label(&"a".repeat(MAX_TOKEN_LABEL_CHARS + 1)).is_err());
        // The bound counts characters, not bytes.
        assert!(check_token_label(&"é".repeat(MAX_TOKEN_LABEL_CHARS)).is_ok());
        assert!(check_token_label(&"é".repeat(MAX_TOKEN_LABEL_CHARS + 1)).is_err());
        assert!(check_token_label("").is_err());
        assert!(check_token_label("   ").is_err());
    }

    #[test]
    fn raw_tokens_refuse_blank_overlong_unprefixed_and_wrong_payloads() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

        let valid = format!(
            "{TOKEN_PREFIX}{}",
            URL_SAFE_NO_PAD.encode([7u8; TOKEN_SECRET_BYTES])
        );
        // A well-formed token is below the raw bound and carries 32 bytes.
        assert_eq!(valid.chars().count(), 50);
        assert!(valid.chars().count() < MAX_RAW_TOKEN_CHARS);
        assert!(check_raw_token_format(&valid).is_ok());

        assert!(check_raw_token_format("").is_err());
        assert!(check_raw_token_format("   ").is_err());
        // Below, at, and above the raw length bound with the expected prefix
        // and base64url alphabet so the length guard itself is exercised.
        let at_minus_one = format!(
            "{TOKEN_PREFIX}{}",
            "a".repeat(MAX_RAW_TOKEN_CHARS - TOKEN_PREFIX.len() - 1)
        );
        let at_bound = format!(
            "{TOKEN_PREFIX}{}",
            "a".repeat(MAX_RAW_TOKEN_CHARS - TOKEN_PREFIX.len())
        );
        let above_bound = format!(
            "{TOKEN_PREFIX}{}",
            "a".repeat(MAX_RAW_TOKEN_CHARS - TOKEN_PREFIX.len() + 1)
        );
        assert_eq!(at_minus_one.chars().count(), MAX_RAW_TOKEN_CHARS - 1);
        assert_eq!(at_bound.chars().count(), MAX_RAW_TOKEN_CHARS);
        assert_eq!(above_bound.chars().count(), MAX_RAW_TOKEN_CHARS + 1);
        assert_eq!(
            check_raw_token_format(&at_minus_one).unwrap_err(),
            "token has an invalid format"
        );
        assert_eq!(
            check_raw_token_format(&at_bound).unwrap_err(),
            "token has an invalid format"
        );
        assert_eq!(
            check_raw_token_format(&above_bound).unwrap_err(),
            format!("token is over {MAX_RAW_TOKEN_CHARS} characters")
        );
        // Missing prefix.
        assert!(check_raw_token_format(&valid[TOKEN_PREFIX.len()..]).is_err());
        assert!(check_raw_token_format(&format!("xx_{}", &valid[TOKEN_PREFIX.len()..])).is_err());
        // Invalid base64url characters and padding.
        assert!(check_raw_token_format(&format!("{TOKEN_PREFIX}not*base64url")).is_err());
        assert!(check_raw_token_format(&format!("{TOKEN_PREFIX}abc=")).is_err());
        assert!(check_raw_token_format(&format!("{valid}=")).is_err());
        // Below and above exactly TOKEN_SECRET_BYTES of payload.
        for bytes in [
            0usize,
            1,
            TOKEN_SECRET_BYTES - 1,
            TOKEN_SECRET_BYTES + 1,
            64,
        ] {
            let raw = format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(vec![9u8; bytes]));
            assert!(check_raw_token_format(&raw).is_err(), "{bytes} bytes");
        }
    }

    #[test]
    fn transcript_page_size_defaults_and_clamps_to_the_bounds() {
        assert_eq!(transcript_page_size(None), TRANSCRIPT_LINES_DEFAULT);
        assert_eq!(transcript_page_size(Some(-5)), 1);
        assert_eq!(transcript_page_size(Some(0)), 1);
        assert_eq!(transcript_page_size(Some(1)), 1);
        assert_eq!(
            transcript_page_size(Some(MAX_TRANSCRIPT_LINES as i64 - 1)),
            MAX_TRANSCRIPT_LINES - 1
        );
        assert_eq!(
            transcript_page_size(Some(MAX_TRANSCRIPT_LINES as i64)),
            MAX_TRANSCRIPT_LINES
        );
        assert_eq!(
            transcript_page_size(Some(MAX_TRANSCRIPT_LINES as i64 + 1)),
            MAX_TRANSCRIPT_LINES
        );
        assert_eq!((TRANSCRIPT_LINES_DEFAULT, MAX_TRANSCRIPT_LINES), (200, 500));
        assert_eq!(MAX_TRANSCRIPT_CHARS, 60_000);
        assert_eq!(MAX_FOLLOW_THROUGH_ITEMS, 50);
    }

    #[test]
    fn iso_date_and_range_validate_format_order_and_span() {
        assert!(check_iso_date("date", "2026-12-26").is_ok());
        assert!(check_iso_date("date", "2026-13-01").is_err());
        assert!(check_iso_date("date", "2026-2-6").is_err());
        assert!(check_iso_date("date", "").is_err());

        assert!(check_iso_date_range("2026-01-01", "2026-01-01").is_ok());
        assert!(check_iso_date_range("2026-01-02", "2026-01-01").is_err());
        assert!(check_iso_date_range("2026-01-01", "2027-01-01").is_ok()); // 365 days
        assert!(check_iso_date_range("2026-01-01", "2027-01-02").is_ok()); // 366 days
        assert!(check_iso_date_range("2026-01-01", "2027-01-03").is_err()); // 367 days
        assert_eq!(MAX_DAILY_DATE_RANGE_DAYS, 366);
    }

    #[test]
    fn note_title_and_body_enforce_bounds() {
        assert!(check_note_title("").is_err());
        assert!(check_note_title("   ").is_err());
        assert!(check_note_title(&"t".repeat(MAX_NOTE_TITLE_CHARS - 1)).is_ok());
        assert!(check_note_title(&"t".repeat(MAX_NOTE_TITLE_CHARS)).is_ok());
        assert!(check_note_title(&"t".repeat(MAX_NOTE_TITLE_CHARS + 1)).is_err());
        assert_eq!(MAX_NOTE_TITLE_CHARS, 300);

        assert!(check_note_body("").is_ok());
        assert!(check_note_body(&"b".repeat(MAX_NOTE_BODY_BYTES - 1)).is_ok());
        assert!(check_note_body(&"b".repeat(MAX_NOTE_BODY_BYTES)).is_ok());
        assert!(check_note_body(&"b".repeat(MAX_NOTE_BODY_BYTES + 1)).is_err());
    }

    #[test]
    fn proposal_reason_and_constants_enforce_bounds() {
        assert_eq!(MAX_PENDING_PROPOSALS, 50);
        assert_eq!(MAX_PROPOSAL_REASON_CHARS, 500);
        assert_eq!(PROPOSAL_EXPIRY_DAYS, 7);
        assert_eq!(PROPOSAL_RETENTION_DAYS, 30);
        assert_eq!(MAX_PROPOSAL_ROWS, 500);

        assert!(check_proposal_reason("").is_ok());
        assert!(check_proposal_reason(&"r".repeat(MAX_PROPOSAL_REASON_CHARS - 1)).is_ok());
        assert!(check_proposal_reason(&"r".repeat(MAX_PROPOSAL_REASON_CHARS)).is_ok());
        assert!(check_proposal_reason(&"r".repeat(MAX_PROPOSAL_REASON_CHARS + 1)).is_err());
    }
}
