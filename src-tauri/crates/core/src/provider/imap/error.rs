//! RFC 5530 IMAP response-code mapping onto [`ProviderError`].
//!
//! `docs/imap-design.md` ("Sync" / "Errors") fixes the table:
//!
//! | IMAP condition                                   | `ProviderError`              |
//! |--------------------------------------------------|------------------------------|
//! | `AUTHENTICATIONFAILED`                           | `ReauthenticationRequired`   |
//! | `UNAVAILABLE`, `INUSE`, `LIMIT`                  | `RetryableServer`            |
//! | dropped conn, timeout                            | `TransientTransport`         |
//! | `OVERQUOTA`                                      | `PermanentClientRejection`   |
//! | `TRYCREATE`                                      | (caller) create + retry once |
//! | `BAD`, and `NO` with an unrecognised code        | `InvalidOperation`           |
//! | `NO` without any code, on a read                 | `TransientTransport`         |
//! | `NO` without any code, on a write                | `OperationRefused`           |
//!
//! Only an explicit authentication failure pauses the account, matching the
//! Gmail rule that only `invalid_grant` forces a reconnect
//! ([`ProviderError::requires_reauthentication`]).
//!
//! `TRYCREATE` is a two-step action, not a single mapped error: the caller
//! creates the target mailbox and retries once. It is modelled here as its own
//! [`ImapFailure::TryCreate`] variant so the connection layer can branch on it;
//! the create-and-retry hook lands with the mailbox/mutation slices (there is
//! no mailbox-create path in Slice 1), so for now it maps to a
//! `TransientTransport` carrying the retry intent, with a `// Slice 3` note.

use async_imap::imap_proto::{Response, ResponseCode, Status};

use crate::provider::ProviderError;

/// A classified IMAP failure, independent of the concrete `async-imap`/IO
/// error type, so the connection layer and the error table are testable
/// without a live server. [`classify_status_text`] builds one from what we can
/// observe at the wire; [`ImapFailure::into_provider_error`] applies the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImapFailure {
    /// `AUTHENTICATIONFAILED` — credentials no longer work.
    AuthenticationFailed(String),
    /// `UNAVAILABLE` / `INUSE` / `LIMIT` — the server is temporarily busy or
    /// throttling us. Maps to `RetryableServer`, so the sync engine backs off.
    ServerUnavailable(String),
    /// A dropped connection, a read/write IO error, or a timeout.
    TransportDropped(String),
    /// `OVERQUOTA` — a durable client-side condition the user must resolve.
    OverQuota(String),
    /// `TRYCREATE` — the target mailbox is absent; create it and retry once.
    TryCreate(String),
    /// A `BAD` response or any other protocol-level rejection with no code we
    /// map specially.
    Bad(String),
    /// A `NO` with no response code at all. RFC 3501 reserves `BAD` for
    /// protocol and client errors; `NO` is an operational failure, such as
    /// Dovecot's "Some messages could not be FETCHed", that usually clears on
    /// its own. It is retried, never treated as a permanent rejection.
    OperationFailed(String),
}

impl ImapFailure {
    /// Apply the RFC 5530 table.
    pub fn into_provider_error(self) -> ProviderError {
        match self {
            ImapFailure::AuthenticationFailed(m) => ProviderError::ReauthenticationRequired(m),
            ImapFailure::ServerUnavailable(m) => ProviderError::RetryableServer(m),
            ImapFailure::TransportDropped(m) => ProviderError::TransientTransport(m),
            ImapFailure::OverQuota(m) => ProviderError::PermanentClientRejection(format!(
                "the mail server reports the account is over its storage quota: {m}"
            )),
            // Slice 3 (mailbox discovery / mutations) owns the create-and-retry
            // hook; there is no CREATE path in Slice 1, so a TRYCREATE here is
            // surfaced as retryable transport with the intent recorded. The
            // connection layer can match `ImapFailure::TryCreate` directly
            // before this fallback once that path exists.
            ImapFailure::TryCreate(m) => ProviderError::TransientTransport(format!(
                "mailbox does not exist (TRYCREATE); create-and-retry lands in Slice 3: {m}"
            )),
            ImapFailure::Bad(m) => ProviderError::InvalidOperation(m),
            ImapFailure::OperationFailed(m) => ProviderError::TransientTransport(format!(
                "the mail server could not complete the request: {m}"
            )),
        }
    }
}

/// Classify an RFC 5530 response code (as `async-imap` parses it) plus the
/// human-readable status text into an [`ImapFailure`]. Recognized typed codes
/// take precedence over diagnostic text. Codes imap-proto does not recognize
/// remain at the start of the information field, including their brackets.
pub fn classify_response_code(code: Option<&ResponseCode<'_>>, text: &str) -> ImapFailure {
    let text = text.trim();
    match code {
        Some(ResponseCode::TryCreate) => ImapFailure::TryCreate(text.to_string()),
        Some(_) => ImapFailure::Bad(text.to_string()),
        None => {
            let code = text
                .strip_prefix('[')
                .and_then(|rest| rest.split_once(']'))
                .map(|(code, _)| code.to_ascii_uppercase());
            match code.as_deref() {
                Some("AUTHENTICATIONFAILED") => ImapFailure::AuthenticationFailed(text.to_string()),
                Some("OVERQUOTA") => ImapFailure::OverQuota(text.to_string()),
                Some("TRYCREATE") => ImapFailure::TryCreate(text.to_string()),
                Some("UNAVAILABLE" | "INUSE" | "LIMIT") => {
                    ImapFailure::ServerUnavailable(text.to_string())
                }
                _ => ImapFailure::Bad(text.to_string()),
            }
        }
    }
}

/// [`classify_response_code`] for a tagged completion with a known status:
/// a `NO` that carries no response code (typed or bracketed) is an
/// [`ImapFailure::OperationFailed`] rather than a protocol error.
pub fn classify_tagged_response(
    status: &Status,
    code: Option<&ResponseCode<'_>>,
    text: &str,
) -> ImapFailure {
    match classify_response_code(code, text) {
        ImapFailure::Bad(text)
            if *status == Status::No && code.is_none() && !text.starts_with('[') =>
        {
            ImapFailure::OperationFailed(text)
        }
        failure => failure,
    }
}

/// Classify bracketed response text or a complete IMAP status line. Only the
/// response-code position is significant; mailbox names and diagnostic text
/// must never determine authentication or retry policy.
pub fn classify_status_text(text: &str) -> ImapFailure {
    let text = text.trim();
    if text.starts_with('[') {
        return classify_response_code(None, text);
    }
    let wire = format!("{text}\r\n");
    if let Ok(([], Response::Done { outcome, .. } | Response::Data { outcome, .. })) =
        Response::parse(wire.as_bytes())
    {
        return classify_response_code(
            outcome.code.as_ref(),
            outcome.information.as_deref().unwrap_or_default(),
        );
    }
    ImapFailure::Bad(text.to_string())
}

/// async-imap 0.12 erases parsed outcomes into two debug-string formats:
/// `check_status_ok` uses `code: ..., info: ...`, while SELECT/FETCH parsers
/// use `outcome: Outcome { code: ..., information: ... }`. Inspect only their
/// leading fields. Unknown codes survive at the start of the quoted
/// information; recognized typed codes must not fall back to that text.
pub(super) fn classify_async_imap_status_text(text: &str) -> ImapFailure {
    let fields = text
        .strip_prefix("code: ")
        .map(|fields| (fields, "None, info: Some(\""))
        .or_else(|| {
            text.strip_prefix("outcome: Outcome { code: ")
                .map(|fields| (fields, "None, information: Some(\""))
        });
    if let Some((fields, information_prefix)) = fields {
        if fields.starts_with("Some(TryCreate), ") {
            return ImapFailure::TryCreate(text.to_string());
        }
        if let Some(information) = fields.strip_prefix(information_prefix) {
            return classify_response_code(None, information);
        }
        return ImapFailure::Bad(text.to_string());
    }
    classify_status_text(text)
}

/// Whether async-imap's debug-formatted status text carries no response code,
/// neither typed (`code: Some(..)`) nor bracketed at the start of the text.
fn async_status_is_uncoded(text: &str) -> bool {
    let information = [
        "code: None, info: Some(\"",
        "outcome: Outcome { code: None, information: Some(\"",
    ]
    .iter()
    .find_map(|prefix| text.strip_prefix(prefix));
    match information {
        Some(information) => !information.trim_start().starts_with('['),
        None if text.starts_with("code: None, info: None")
            || text.starts_with("outcome: Outcome { code: None, information: None") =>
        {
            true
        }
        None if text.starts_with("code: ") || text.starts_with("outcome: ") => false,
        None => !text.trim_start().starts_with('['),
    }
}

/// Map an `async-imap` error directly to a [`ProviderError`], classifying IO /
/// connection-drop kinds as transient and parsing any protocol status text
/// through [`classify_status_text`]. This is the single entry point the
/// connection layer calls.
pub fn map_imap_error(err: &async_imap::error::Error) -> ProviderError {
    use async_imap::error::Error as E;
    let failure = match err {
        // A `No`/`Bad` tagged response carries the server's status text, where
        // the RFC 5530 code word lives.
        E::No(text) | E::Bad(text) => classify_async_imap_status_text(text),
        // Connection-level failures: dropped socket or IO error. All transient
        // transport.
        E::ConnectionLost => ImapFailure::TransportDropped("connection lost".to_string()),
        E::Io(io) => ImapFailure::TransportDropped(format!("io error: {io}")),
        // Anything else (parse errors, protocol validation) is a client-side
        // invalid operation we should not retry blindly.
        other => ImapFailure::Bad(format!("{other}")),
    };
    failure.into_provider_error()
}

/// The server's text when `err` is a `NO` that carries no response code at
/// all, neither typed nor bracketed.
fn uncoded_no_detail(err: &async_imap::error::Error) -> Option<String> {
    if let async_imap::error::Error::No(text) = err {
        if let ImapFailure::Bad(detail) = classify_async_imap_status_text(text) {
            if async_status_is_uncoded(text) {
                // async-imap's debug text closes the quoted information.
                let detail = detail
                    .strip_suffix("\")")
                    .map_or(detail.clone(), str::to_owned);
                return Some(detail);
            }
        }
    }
    None
}

/// [`map_imap_error`] for the LOGIN step and the SASL `AUTHENTICATE` step.
/// RFC 3501 section 6.2.3 defines a
/// tagged `NO` to LOGIN as "user name or password rejected", so one with no
/// response code, or with `AUTHORIZATIONFAILED` or `EXPIRED`, is an
/// authentication failure (as is `AUTHENTICATIONFAILED`, which the table
/// already maps). `UNAVAILABLE`, `INUSE` and `LIMIT` are retryable server errors, and a `BAD`, a
/// dropped connection, or any other coded `NO` keeps its mapping. Used only
/// for LOGIN/`AUTHENTICATE`: on any other command an uncoded `NO` is no
/// statement about the credentials. A SASL challenge that cannot even be
/// parsed also maps here, to a fixed reauthentication message (see the
/// implementation) — never with server text interpolated.
pub fn map_login_error(err: &async_imap::error::Error) -> ProviderError {
    // A SASL `AUTHENTICATE` exchange can fail before any tagged response —
    // most often an undecodable error challenge. That is an authentication
    // failure. The parse detail carries raw server challenge text, so it is
    // deliberately NOT echoed into the mapped error: a fixed message keeps
    // challenge bytes (and anything a hostile server put in them) out of
    // errors and logs, and no credential material can ride along.
    if matches!(
        err,
        async_imap::error::Error::Parse(async_imap::error::ParseError::Authentication(..))
    ) {
        return ProviderError::ReauthenticationRequired(
            "the IMAP server rejected authentication".into(),
        );
    }
    if let async_imap::error::Error::No(text) = err {
        if let ImapFailure::Bad(detail) = classify_async_imap_status_text(text) {
            let code = detail
                .strip_prefix('[')
                .and_then(|rest| rest.split_once(']'))
                .map(|(code, _)| code.to_ascii_uppercase());
            let rejected = async_status_is_uncoded(text)
                || matches!(code.as_deref(), Some("AUTHORIZATIONFAILED" | "EXPIRED"));
            if rejected {
                return ImapFailure::AuthenticationFailed(strip_debug_close(detail))
                    .into_provider_error();
            }
        }
    }
    map_imap_error(err)
}

/// async-imap's debug text closes the quoted information with `")`.
fn strip_debug_close(detail: String) -> String {
    detail
        .strip_suffix("\")")
        .map_or(detail.clone(), str::to_owned)
}

/// [`map_imap_error`] for a command that only reads. There a `NO` with no
/// response code is an operational failure that usually clears on its own, so
/// it is retried rather than treated as a permanent invalid operation. A `BAD`,
/// or a `NO` carrying any code, keeps its mapping.
pub fn map_read_error(err: &async_imap::error::Error) -> ProviderError {
    match uncoded_no_detail(err) {
        Some(detail) => ImapFailure::OperationFailed(detail).into_provider_error(),
        None => map_imap_error(err),
    }
}

/// [`map_imap_error`] for a command that changes server state. An uncoded `NO`
/// (Gmail's `NO System Error (Failure)` when it throttles) becomes
/// [`ProviderError::OperationRefused`]: the mutation queue retries it a bounded
/// number of times before treating it as a permanent rejection, because a
/// refused change must not be retried forever.
pub fn map_write_error(err: &async_imap::error::Error) -> ProviderError {
    match uncoded_no_detail(err) {
        Some(detail) => ProviderError::OperationRefused(detail),
        None => map_imap_error(err),
    }
}

/// [`classify_tagged_response`] for the tagged completion of a write command:
/// an uncoded `NO` is [`ProviderError::OperationRefused`], everything else
/// follows the RFC 5530 table.
pub fn classify_write_completion(
    status: &Status,
    code: Option<&ResponseCode<'_>>,
    text: &str,
) -> ProviderError {
    match classify_tagged_response(status, code, text) {
        ImapFailure::OperationFailed(detail) => ProviderError::OperationRefused(detail),
        failure => failure.into_provider_error(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_failed_requires_reauthentication_and_pauses_the_account() {
        let err = ImapFailure::AuthenticationFailed("[AUTHENTICATIONFAILED] bad creds".into())
            .into_provider_error();
        assert!(matches!(err, ProviderError::ReauthenticationRequired(_)));
        assert!(err.requires_reauthentication());
        // A wrong password is not fixed by retrying the mutation.
        assert!(!err.retry_mutation());
    }

    #[test]
    fn unavailable_inuse_and_limit_are_retryable_server_errors() {
        for failure in [
            ImapFailure::ServerUnavailable("[UNAVAILABLE] try later".into()),
            ImapFailure::ServerUnavailable("[INUSE] too many connections".into()),
            ImapFailure::ServerUnavailable("[LIMIT] too many requests".into()),
        ] {
            let err = failure.into_provider_error();
            assert!(
                matches!(err, ProviderError::RetryableServer(_)),
                "expected RetryableServer, got {err:?}"
            );
            assert!(err.retry_mutation());
            assert!(!err.requires_reauthentication());
        }
    }

    #[test]
    fn limit_is_recognised_only_at_the_response_code_position() {
        for text in [
            "[LIMIT] too many requests",
            "[limit] too many requests",
            "[Limit] too many requests",
            "  [LIMIT]  padded",
        ] {
            assert!(
                matches!(
                    classify_status_text(text),
                    ImapFailure::ServerUnavailable(_)
                ),
                "{text}"
            );
            assert!(
                matches!(
                    classify_response_code(None, text),
                    ImapFailure::ServerUnavailable(_)
                ),
                "{text}"
            );
        }
        assert!(matches!(
            classify_status_text("a1 NO [LIMIT] too many requests"),
            ImapFailure::ServerUnavailable(_)
        ));
        assert!(matches!(
            classify_status_text("a1 no [limit] slow down"),
            ImapFailure::ServerUnavailable(_)
        ));
        // Anywhere else, or as part of a longer code word, it does not count.
        for text in [
            "[NONEXISTENT] Unknown mailbox: LIMIT",
            "[NONEXISTENT] LIMIT",
            "[LIMITS] nope",
            "[X-LIMIT] nope",
            "LIMIT exceeded",
            "a1 NO LIMIT exceeded",
            "a1 NO [CONTACTADMIN] LIMIT",
            "a1 NO [] LIMIT",
            "",
        ] {
            assert!(
                matches!(
                    classify_status_text(text),
                    ImapFailure::Bad(_) | ImapFailure::OperationFailed(_)
                ),
                "{text}"
            );
        }
        // The bracketed text async-imap erases a tagged NO into, in both of its
        // debug formats; the typed path never carries LIMIT, so a typed code
        // beats bracketed diagnostics.
        for text in [
            "code: None, info: Some(\"[LIMIT] slow down\")",
            "code: None, info: Some(\"[limit] slow down\")",
            "outcome: Outcome { code: None, information: Some(\"[LIMIT] slow down\") }",
        ] {
            assert!(
                matches!(
                    classify_async_imap_status_text(text),
                    ImapFailure::ServerUnavailable(_)
                ),
                "{text}"
            );
        }
        assert!(matches!(
            classify_async_imap_status_text("code: None, info: Some(\"Mailbox LIMIT reached\")"),
            ImapFailure::Bad(_)
        ));
        assert!(matches!(
            classify_response_code(Some(&ResponseCode::Alert), "[LIMIT] diagnostic"),
            ImapFailure::Bad(_)
        ));
        assert!(matches!(
            classify_tagged_response(&Status::No, None, "[LIMIT] slow down"),
            ImapFailure::ServerUnavailable(_)
        ));
    }

    #[test]
    fn drop_and_timeout_are_transient_transport() {
        for failure in [
            ImapFailure::TransportDropped("connection lost".into()),
            ImapFailure::TransportDropped("io error: timed out".into()),
        ] {
            let err = failure.into_provider_error();
            assert!(
                matches!(err, ProviderError::TransientTransport(_)),
                "expected TransientTransport, got {err:?}"
            );
            assert!(!err.requires_reauthentication());
        }
    }

    #[test]
    fn overquota_is_a_readable_permanent_client_rejection() {
        let err = ImapFailure::OverQuota("[OVERQUOTA] mailbox full".into()).into_provider_error();
        match err {
            ProviderError::PermanentClientRejection(msg) => {
                assert!(msg.contains("over its storage quota"), "{msg}");
            }
            other => panic!("expected PermanentClientRejection, got {other:?}"),
        }
    }

    #[test]
    fn bad_is_an_invalid_operation() {
        let err = ImapFailure::Bad("[BAD] command unrecognised".into()).into_provider_error();
        assert!(matches!(err, ProviderError::InvalidOperation(_)));
    }

    #[test]
    fn trycreate_is_recognised_and_carries_the_slice_3_retry_intent() {
        // Classification picks the TryCreate variant out of the status text...
        let failure = classify_status_text("[TRYCREATE] Mailbox doesn't exist: Archive");
        assert_eq!(
            failure,
            ImapFailure::TryCreate("[TRYCREATE] Mailbox doesn't exist: Archive".into())
        );
        // ...and until the Slice 3 create-and-retry hook exists it maps to a
        // retryable transport error that names the deferral.
        let err = failure.into_provider_error();
        match err {
            ProviderError::TransientTransport(msg) => {
                assert!(msg.contains("TRYCREATE"), "{msg}");
                assert!(msg.contains("Slice 3"), "{msg}");
            }
            other => panic!("expected TransientTransport, got {other:?}"),
        }
    }

    #[test]
    fn status_text_classification_is_server_neutral_and_case_insensitive() {
        assert!(matches!(
            classify_status_text("a01 no [authenticationfailed] Invalid credentials"),
            ImapFailure::AuthenticationFailed(_)
        ));
        assert!(matches!(
            classify_status_text("* BYE [UNAVAILABLE] Server shutting down"),
            ImapFailure::ServerUnavailable(_)
        ));
        // No recognised code => Bad / InvalidOperation.
        assert!(matches!(
            classify_status_text("a02 NO Something unexpected"),
            ImapFailure::Bad(_)
        ));
    }

    #[test]
    fn the_write_path_classifies_an_uncoded_no_as_a_refusal() {
        let uncoded = async_imap::error::Error::No(
            "code: None, info: Some(\"System Error (Failure)\")".into(),
        );
        // Non-write commands (login, select) keep the permanent mapping.
        assert!(matches!(
            map_imap_error(&uncoded),
            ProviderError::InvalidOperation(_)
        ));
        match map_write_error(&uncoded) {
            ProviderError::OperationRefused(text) => assert_eq!(text, "System Error (Failure)"),
            other => panic!("expected OperationRefused, got {other:?}"),
        }
        // The mutation queue owns the bounded retry, not `retry_mutation`.
        assert!(!map_write_error(&uncoded).retry_mutation());
        // A coded NO or a BAD stays a permanent invalid operation on writes.
        for text in [
            "code: None, info: Some(\"[NOPERM] denied\")",
            "code: None, info: Some(\"[READ-ONLY] read only\")",
        ] {
            let err = map_write_error(&async_imap::error::Error::No(text.into()));
            assert!(matches!(err, ProviderError::InvalidOperation(_)), "{err:?}");
        }
        let bad = map_write_error(&async_imap::error::Error::Bad(
            "code: None, info: Some(\"syntax\")".into(),
        ));
        assert!(matches!(bad, ProviderError::InvalidOperation(_)), "{bad:?}");
    }

    #[test]
    fn a_login_no_is_an_authentication_failure_unless_the_server_is_unavailable() {
        let no = |text: &str| async_imap::error::Error::No(text.into());
        // Structurally different uncoded rejections, and the codes that say
        // the credentials or account are refused.
        for text in [
            "code: None, info: Some(\"LOGIN failed.\")",
            "code: None, info: Some(\"Invalid login or password\")",
            "code: None, info: Some(\"[AUTHORIZATIONFAILED] not authorized\")",
            "code: None, info: Some(\"[EXPIRED] password expired\")",
            "code: None, info: Some(\"[AUTHENTICATIONFAILED] bad credentials\")",
        ] {
            let err = map_login_error(&no(text));
            assert!(err.requires_reauthentication(), "{text}: {err:?}");
        }
        for text in [
            "code: None, info: Some(\"[UNAVAILABLE] try later\")",
            "code: None, info: Some(\"[INUSE] too many connections\")",
            "code: None, info: Some(\"[LIMIT] too many logins\")",
        ] {
            let err = map_login_error(&no(text));
            assert!(
                matches!(err, ProviderError::RetryableServer(_)),
                "{text}: {err:?}"
            );
        }
        // A coded NO that is not about the credentials, a BAD, and a dropped
        // connection keep their mapping.
        assert!(matches!(
            map_login_error(&no("code: None, info: Some(\"[CONTACTADMIN] call us\")")),
            ProviderError::InvalidOperation(_)
        ));
        assert!(matches!(
            map_login_error(&async_imap::error::Error::Bad(
                "code: None, info: Some(\"syntax\")".into()
            )),
            ProviderError::InvalidOperation(_)
        ));
        assert!(matches!(
            map_login_error(&async_imap::error::Error::ConnectionLost),
            ProviderError::TransientTransport(_)
        ));
        // Other commands are unaffected.
        assert!(matches!(
            map_imap_error(&no("code: None, info: Some(\"LOGIN failed.\")")),
            ProviderError::InvalidOperation(_)
        ));
    }

    #[test]
    fn a_write_completion_without_a_code_is_a_refusal() {
        assert!(matches!(
            classify_write_completion(&Status::No, None, "System Error (Failure)"),
            ProviderError::OperationRefused(_)
        ));
        assert!(matches!(
            classify_write_completion(&Status::No, None, "[NOPERM] denied"),
            ProviderError::InvalidOperation(_)
        ));
        assert!(matches!(
            classify_write_completion(&Status::Bad, None, "syntax"),
            ProviderError::InvalidOperation(_)
        ));
        assert!(matches!(
            classify_write_completion(&Status::No, None, "[OVERQUOTA] full"),
            ProviderError::PermanentClientRejection(_)
        ));
    }

    #[test]
    fn async_imap_connection_loss_maps_to_transient_transport() {
        let err = map_imap_error(&async_imap::error::Error::ConnectionLost);
        assert!(matches!(err, ProviderError::TransientTransport(_)));
    }

    #[test]
    fn async_imap_no_response_text_is_classified_through_the_table() {
        let err = map_imap_error(&async_imap::error::Error::No(
            "[AUTHENTICATIONFAILED] nope".into(),
        ));
        assert!(matches!(err, ProviderError::ReauthenticationRequired(_)));
    }

    #[test]
    fn diagnostic_text_and_partial_code_names_do_not_change_error_policy() {
        for text in [
            "[NONEXISTENT] Unknown mailbox: INUSE",
            "[NONEXISTENT] Unknown mailbox: AUTHENTICATIONFAILED",
            "Unknown mailbox: OVERQUOTA",
            "Mailbox doesn't exist: [TRYCREATE]",
            "[UNAVAILABLE-LATER] try again",
            "[AUTHENTICATIONFAILED_EXTRA] unrelated code",
            "[AUTHENTICATIONFAILED missing closing bracket",
        ] {
            assert!(
                matches!(classify_status_text(text), ImapFailure::Bad(_)),
                "diagnostic text must not be interpreted as a response code: {text}"
            );
        }
    }

    #[test]
    fn typed_response_codes_take_precedence_over_diagnostic_text() {
        assert!(matches!(
            classify_response_code(Some(&ResponseCode::TryCreate), "AUTHENTICATIONFAILED"),
            ImapFailure::TryCreate(_)
        ));
        assert!(matches!(
            classify_response_code(
                Some(&ResponseCode::Alert),
                "[AUTHENTICATIONFAILED] diagnostic"
            ),
            ImapFailure::Bad(_)
        ));
        assert!(matches!(
            classify_status_text("a1 NO [UNAVAILABLE] backend AUTHENTICATIONFAILED"),
            ImapFailure::ServerUnavailable(_)
        ));
    }

    // Phase 3 run 1: the classification the WRITE paths rely on, driven through
    // the SAME RFC 5530 map. Each row is the server response a store / copy /
    // move / expunge can draw, mapped to the ProviderError whose retry policy
    // is correct for a mutation: OVERQUOTA and a read-only / no-permission
    // selection are PERMANENT (retrying cannot succeed); UNAVAILABLE and a
    // dropped connection are TRANSIENT (the engine retries); NONEXISTENT is a
    // permanent InvalidOperation (the target is simply gone — distinct from
    // TRYCREATE, which the write layer surfaces as its own typed outcome).
    #[test]
    fn write_path_response_codes_classify_with_the_right_retry_policy() {
        use crate::provider::ProviderError;
        type Case = (&'static str, fn(&ProviderError) -> bool);
        let cases: &[Case] = &[
            // OVERQUOTA — permanent, the user must free space.
            ("a1 NO [OVERQUOTA] mailbox full", |e| {
                matches!(e, ProviderError::PermanentClientRejection(_))
            }),
            // A read-only / no-permission selection — writes are impossible,
            // permanent. (These arrive without a recognised RFC 5530 code word,
            // so they map to InvalidOperation, which the engine treats as a
            // permanent mutation failure — never a retry.)
            ("a2 NO [READ-ONLY] mailbox is read-only", |e| {
                matches!(e, ProviderError::InvalidOperation(_))
            }),
            ("a3 NO [NOPERM] insufficient rights", |e| {
                matches!(e, ProviderError::InvalidOperation(_))
            }),
            // NONEXISTENT — the target mailbox is gone (NOT TryCreate).
            ("a4 NO [NONEXISTENT] no such mailbox", |e| {
                matches!(e, ProviderError::InvalidOperation(_))
            }),
            // UNAVAILABLE / LIMIT — throttling, retry with backoff.
            ("a5 NO [UNAVAILABLE] try later", |e| {
                matches!(e, ProviderError::RetryableServer(_))
            }),
            ("a6 NO [LIMIT] too many requests", |e| {
                matches!(e, ProviderError::RetryableServer(_))
            }),
        ];
        for (response, ok) in cases {
            let err = classify_status_text(response).into_provider_error();
            assert!(ok(&err), "{response} classified wrongly: {err:?}");
            // None of these pauses the account (only AUTHENTICATIONFAILED does).
            assert!(!err.requires_reauthentication(), "{response}");
        }
        // A dropped connection mid-write is transient.
        let dropped = map_imap_error(&async_imap::error::Error::ConnectionLost);
        assert!(matches!(dropped, ProviderError::TransientTransport(_)));
        // A read-only / no-permission mutation is a PERMANENT failure, so the
        // mutation queue rolls back rather than retrying forever.
        let read_only = classify_status_text("a2 NO [READ-ONLY] x").into_provider_error();
        assert!(
            !read_only.retry_mutation(),
            "read-only is a permanent write failure"
        );
    }

    #[test]
    fn malformed_sasl_challenge_maps_to_reauth_without_echoing_server_text() {
        // SASL AUTHENTICATE with an undecodable challenge: async-imap surfaces
        // Parse(Authentication(challenge_text, ..)). The login mapping must
        // classify it as a credential rejection with a FIXED message — the
        // server-supplied challenge text is never interpolated.
        let err = async_imap::error::Error::Parse(async_imap::error::ParseError::Authentication(
            "SECRETCHALLENGETEXT".to_string(),
            None,
        ));
        let mapped = map_login_error(&err);
        assert!(
            matches!(mapped, ProviderError::ReauthenticationRequired(_)),
            "malformed SASL challenge is a credential rejection, got {mapped:?}"
        );
        let shown = format!("{mapped} | {mapped:?}");
        assert!(
            !shown.contains("SECRETCHALLENGETEXT"),
            "challenge text must not be echoed: {shown}"
        );

        // The generic parse path (not a login) keeps its existing mapping:
        // map_imap_error does not turn parse failures into reauth.
        assert!(matches!(
            map_imap_error(&err),
            ProviderError::InvalidOperation(_)
        ));
    }
}
