//! The synchronized entity vocabulary shared by every replicated-sync crate:
//! which application-owned entity types may cross a device boundary, and the
//! payload contract each one must satisfy. Compose drafts are the one kind
//! of authored mail that syncs. Received mail, credentials, attachment
//! bytes and other device-only data have no entity type here, so no sync
//! path can carry them.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const MAX_SIGNATURE_HTML_BYTES: usize = 180_000;
pub const MAX_SIGNATURE_TEXT_BYTES: usize = 32_000;

pub const MAX_PAYLOAD_BYTES: usize = 256 * 1024;
/// Most serialized content one synchronized draft may carry. A larger draft
/// stays on its own device.
pub const MAX_SYNCED_DRAFT_BYTES: usize = 512 * 1024;
/// Most serialized content all synchronized drafts together may carry, so
/// drafts leave room for everything else in one snapshot.
pub const MAX_SYNCED_DRAFTS_TOTAL_BYTES: usize = 8 * 1024 * 1024;

/// Maximum byte length of an entity id in a replica snapshot.
/// Re-exported by `threestrands_sync_envelope::limits`.
pub const MAX_ENTITY_ID_BYTES: usize = 320;
/// Maximum byte length of a field name in a replica snapshot.
/// Re-exported by `threestrands_sync_envelope::limits`.
pub const MAX_FIELD_NAME_BYTES: usize = 200;
/// Maximum serialized JSON byte length of a single field value in a replica
/// snapshot. Re-exported by `threestrands_sync_envelope::limits` so protocol
/// validation, replica writes, and snapshot sealing enforce one bound.
pub const MAX_VALUE_BYTES: usize = 96 * 1024;

pub const MAX_SNIPPET_NAME_CHARS: usize = 200;
pub const MAX_SNIPPET_BODY_CHARS: usize = 32_000;
/// Most bytes one snippet's body may take in a snapshot, measured as its
/// JSON encoding (quotes and escapes included). Equal to `MAX_VALUE_BYTES`.
pub const MAX_SNIPPET_BODY_BYTES: usize = MAX_VALUE_BYTES;

/// Most bytes one note's body may take in a snapshot, measured as its JSON
/// encoding (quotes and escapes included), which is how the envelope
/// measures a field value. Equal to `MAX_VALUE_BYTES`: the body is one
/// field, so this is the most a snapshot can carry for it.
pub const MAX_NOTE_BODY_BYTES: usize = MAX_VALUE_BYTES;
/// Most characters in a note's title.
pub const MAX_NOTE_TITLE_CHARS: usize = 200;
/// Local indexes refuse partial results above these bounds.
pub const MAX_NOTE_TASKS: usize = 500;
pub const MAX_NOTE_ENTITY_LINKS: usize = 500;
pub const MAX_NOTE_REFERENCE_BYTES: usize = 2_048;
/// Most bytes every note together may take in a snapshot, measured as the
/// JSON encoding of each note's fields. A snapshot holds at most 4 MB after
/// compression, shared with every other synchronized type. Text that
/// doesn't compress (a pasted key or encoded image) must still fit, so the
/// budget leaves room below that limit without counting on compression.
pub const MAX_SYNCED_NOTES_TOTAL_BYTES: usize = 3_584 * 1024;
/// A daily note's entity id is this prefix and its `YYYY-MM-DD` date, so
/// two devices that start the same day's note offline write one entity.
pub const DAILY_NOTE_ID_PREFIX: &str = "daily:";
/// Largest file one note attachment may hold. The file's bytes travel as
/// their own sealed objects, never inside a snapshot; the snapshot carries
/// only the attachment's description (`EntityType::NoteAttachment`).
pub const MAX_NOTE_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
/// Most attachments all notes together may hold. Each one's description
/// takes about 400 bytes of the snapshot, so this bounds their share.
pub const MAX_SYNCED_NOTE_ATTACHMENTS: usize = 2_000;
/// Most characters in a note attachment's file name.
pub const MAX_NOTE_ATTACHMENT_NAME_CHARS: usize = 255;
/// Largest file one task attachment may hold. The file's bytes travel as
/// their own sealed objects, never inside a snapshot; the snapshot carries
/// only the attachment's description (`EntityType::TaskAttachment`).
pub const MAX_TASK_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
/// Most attachments all tasks together may hold. Each one's description
/// takes about 400 bytes of the snapshot, so this bounds their share.
pub const MAX_SYNCED_TASK_ATTACHMENTS: usize = 2_000;
/// Most characters in a task attachment's file name.
pub const MAX_TASK_ATTACHMENT_NAME_CHARS: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityType {
    Task,
    Snippet,
    SplitInbox,
    MailAccount,
    CalendarAccount,
    CalendarSelection,
    Preferences,
    Retention,
    Contact,
    // New variants go last: the derived order is the snapshots' canonical field order.
    Goal,
    ContactGroup,
    ScheduledSendSummary,
    /// A muted sender. Added in 0.122.0; an earlier build cannot open a
    /// snapshot that holds one.
    SenderRule,
    Signature,
    SignatureDefaults,
    /// A compose draft. Added in 0.147.0; an earlier build cannot open a
    /// snapshot that holds one.
    Draft,
    /// Explicit delivery-pattern evidence, added in 0.173.0. Older builds
    /// cannot open a snapshot containing this entity type.
    SenderConfirmation,
    /// Conversation return schedules; older apps must update before sharing these snapshots.
    ConversationSnooze,
    /// A Markdown note. An earlier build cannot open a snapshot that holds one.
    Note,
    /// A file attached to a note: its name, type, size, hash, and where its
    /// sealed bytes are. An earlier build cannot open a snapshot that holds one.
    NoteAttachment,
    /// A meeting time a sent reply offered, held in ThreeStrands only (never
    /// on a calendar). An earlier build cannot open a snapshot that holds one.
    OfferedTimeHold,
    /// A file attached to a task: its name, type, size, hash, and where its
    /// sealed bytes are. An earlier build cannot open a snapshot that holds one.
    TaskAttachment,
}

/// Most `To` recipients one offered-time hold records.
pub const MAX_OFFERED_TIME_HOLD_RECIPIENTS: usize = 20;
/// Longest calendar event title an offered-time hold's conflict keeps.
pub const MAX_OFFERED_TIME_HOLD_CONFLICT_TITLE_CHARS: usize = 300;

/// Most web origins one remembered delivery pattern may contain.
pub const MAX_SENDER_CONFIRMATION_ORIGINS: usize = 500;

/// Most members one synchronized contact group may list.
pub const MAX_CONTACT_GROUP_MEMBERS: usize = 500;
/// Prefix of a contact group's per-member field: `member:<contact id>` is
/// `true` while the contact belongs to the group.
pub const CONTACT_GROUP_MEMBER_PREFIX: &str = "member:";

impl EntityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Snippet => "snippet",
            Self::SplitInbox => "split_inbox",
            Self::MailAccount => "mail_account",
            Self::CalendarAccount => "calendar_account",
            Self::CalendarSelection => "calendar_selection",
            Self::Preferences => "preferences",
            Self::Retention => "retention",
            Self::Contact => "contact",
            Self::Goal => "goal",
            Self::ContactGroup => "contact_group",
            Self::ScheduledSendSummary => "scheduled_send_summary",
            Self::SenderRule => "sender_rule",
            Self::Signature => "signature",
            Self::SignatureDefaults => "signature_defaults",
            Self::Draft => "draft",
            Self::SenderConfirmation => "sender_confirmation",
            Self::ConversationSnooze => "conversation_snooze",
            Self::Note => "note",
            Self::NoteAttachment => "note_attachment",
            Self::OfferedTimeHold => "offered_time_hold",
            Self::TaskAttachment => "task_attachment",
        }
    }

    pub fn validate_payload(self, payload: &Value) -> Result<(), String> {
        let object = payload
            .as_object()
            .ok_or_else(|| "A synchronized record must be a JSON object".to_string())?;
        let limit = if self == Self::Draft {
            MAX_SYNCED_DRAFT_BYTES + 64 * 1024
        } else {
            MAX_PAYLOAD_BYTES
        };
        if serde_json::to_vec(payload).map_err(display)?.len() > limit {
            return Err("The synchronized record is too large".to_string());
        }
        match self {
            Self::ScheduledSendSummary => {
                if object.len() != 1 {
                    return Err("A scheduled summary contains only a report".into());
                }
                let report: ScheduledSendReport =
                    serde_json::from_value(object.get("report").cloned().unwrap_or(Value::Null))
                        .map_err(display)?;
                report.validate()?;
            }
            Self::Task => validate_task(object)?,
            Self::Note => validate_note(object)?,
            Self::NoteAttachment => validate_note_attachment(object)?,
            Self::TaskAttachment => validate_task_attachment(object)?,
            Self::Snippet => validate_snippet(object)?,
            Self::Signature => {
                // Signature IDs also have a UTF-8 byte limit.
                if required_string(object, "id", 128)?.len() > 128 {
                    return Err("Signature id is too large".into());
                }
                required_string(object, "name", 200)?;
                let (html, text) = signature_content(payload)?;
                if html.trim().is_empty()
                    || html.len() > MAX_SIGNATURE_HTML_BYTES
                    || text.len() > MAX_SIGNATURE_TEXT_BYTES
                {
                    return Err("Signature content is too large or empty".into());
                }
            }
            Self::SignatureDefaults => validate_signature_defaults(object)?,
            Self::Draft => {
                draft_content(payload)?;
            }
            Self::SenderConfirmation => validate_sender_confirmation(object)?,
            Self::ConversationSnooze => validate_conversation_snooze(object)?,
            Self::OfferedTimeHold => validate_offered_time_hold(object)?,
            Self::SenderRule => {
                required_string(object, "id", 128)?;
                required_string(object, "accountId", 320)?;
                enum_string(object, "matchKind", &["address", "domain"])?;
                required_string(object, "matchValue", 320)?;
                enum_string(object, "action", &["mute", "block"])?;
                // Mark Spam blocks one address, never a whole domain.
                if object.get("action").and_then(Value::as_str) == Some("block") {
                    enum_string(object, "matchKind", &["address"])?;
                }
                required_string(object, "createdAt", 64)?;
            }
            Self::SplitInbox => {
                required_string(object, "name", 200)?;
                enum_string(object, "matchKind", &["domain", "label", "pattern"])?;
                required_string(object, "matchValue", 2_048)?;
                required_string(object, "accountId", 320)?;
            }
            Self::MailAccount => {
                required_string(object, "email", 320)?;
                required_string(object, "provider", 40)?;
                required_string(object, "color", 20)?;
                optional_string(object, "nickname", 200)?;
                if object
                    .get("nickname")
                    .and_then(Value::as_str)
                    .is_some_and(|name| {
                        name.trim().is_empty() || name.chars().any(char::is_control)
                    })
                {
                    return Err("nickname is invalid".to_string());
                }
            }
            Self::CalendarAccount => {
                required_string(object, "email", 320)?;
                optional_string(object, "provider", 40)?;
            }
            Self::CalendarSelection => validate_calendar_selection(object)?,
            Self::Preferences => validate_preferences(object)?,
            Self::Retention => {
                if !matches!(
                    object.get("days"),
                    Some(Value::Null) | Some(Value::Number(_))
                ) {
                    return Err("Retention days must be a number or null".to_string());
                }
            }
            Self::Goal => validate_goal(object)?,
            Self::ContactGroup => validate_contact_group(object)?,
            Self::Contact => validate_contact(object)?,
        }
        for (key, value) in object {
            // Portable signatures carry unchunked `html` / `text` up to
            // `MAX_SIGNATURE_HTML_BYTES` / `MAX_SIGNATURE_TEXT_BYTES`; replication
            // splits both into bounded `<kind>:<hash>:<index>` fields first.
            if self == Self::Signature
                && object.contains_key("html")
                && matches!(key.as_str(), "html" | "text")
            {
                continue;
            }
            if key.is_empty() || key.len() > MAX_FIELD_NAME_BYTES {
                return Err(format!("{key} field name is too large to sync"));
            }
            if json_value_bytes(value) > MAX_VALUE_BYTES {
                return Err(format!("{key} is too large to sync"));
            }
        }
        Ok(())
    }
}

/// The portable model uses html/text. Replication writes an atomic content
/// hash plus bounded, hash-addressed chunks, so HTML with an embedded logo
/// fits the envelope's per-value budget without mixing concurrent edits.
pub fn signature_content(payload: &Value) -> Result<(String, String), String> {
    let object = payload.as_object().ok_or("Invalid signature content")?;
    if object.contains_key("html") {
        if object
            .keys()
            .any(|key| !["id", "name", "html", "text"].contains(&key.as_str()))
        {
            return Err("Unknown signature field".into());
        }
        return Ok((
            object["html"]
                .as_str()
                .ok_or("Signature HTML must be a string")?
                .into(),
            object
                .get("text")
                .and_then(Value::as_str)
                .ok_or("Signature text must be a string")?
                .into(),
        ));
    }
    let hash = object
        .get("contentHash")
        .and_then(Value::as_str)
        .ok_or("Missing signature content hash")?;
    if hash.len() != 64 || !hash.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("Invalid signature content hash".into());
    }
    let mut html = std::collections::BTreeMap::new();
    let mut text = std::collections::BTreeMap::new();
    for (key, value) in object {
        if ["id", "name", "contentHash"].contains(&key.as_str()) {
            continue;
        }
        let mut parts = key.split(':');
        let kind = parts.next().unwrap_or_default();
        let version = parts.next().unwrap_or_default();
        let index = parts.next().unwrap_or_default();
        let number: usize = index.parse().map_err(|_| "Invalid signature chunk index")?;
        if version != hash || index != number.to_string() || parts.next().is_some() {
            return Err("Invalid signature chunk identity".into());
        }
        let value = value.as_str().ok_or("Invalid signature chunk")?;
        match kind {
            "html" => {
                html.insert(number, value);
            }
            "text" => {
                text.insert(number, value);
            }
            _ => return Err("Unknown signature field".into()),
        }
    }
    let join = |chunks: std::collections::BTreeMap<usize, &str>| -> Result<String, String> {
        if chunks.is_empty() {
            return Err("Missing signature content chunks".into());
        }
        let mut result = String::new();
        for (expected, (index, value)) in chunks.into_iter().enumerate() {
            if expected != index {
                return Err("Missing signature content chunk".into());
            }
            result.push_str(value);
        }
        Ok(result)
    };
    Ok((join(html)?, join(text)?))
}

/// A synchronized draft is `id`, a `contentHash`, and hash-addressed
/// `content:<hash>:<index>` chunks of the draft's JSON. Every field lives in
/// the one content value, so concurrent edits conflict as whole drafts and
/// never mix one device's subject with another's body. Returns the joined
/// content after checking its identity, bounds and hash shape; callers check
/// the hash itself and parse the draft.
pub fn draft_content(payload: &Value) -> Result<String, String> {
    let object = payload.as_object().ok_or("Invalid draft")?;
    required_string(object, "id", 128)?;
    let hash = object
        .get("contentHash")
        .and_then(Value::as_str)
        .ok_or("Missing draft content hash")?;
    if hash.len() != 64 || !hash.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("Invalid draft content hash".into());
    }
    let mut chunks = std::collections::BTreeMap::new();
    for (key, value) in object {
        if ["id", "contentHash"].contains(&key.as_str()) {
            continue;
        }
        let mut parts = key.split(':');
        let (kind, version, index) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let number: usize = index.parse().map_err(|_| "Invalid draft chunk index")?;
        if kind != "content"
            || version != hash
            || index != number.to_string()
            || parts.next().is_some()
        {
            return Err("Unknown draft field".into());
        }
        chunks.insert(number, value.as_str().ok_or("Invalid draft chunk")?);
    }
    if chunks.is_empty() {
        return Err("Missing draft content".into());
    }
    let mut content = String::new();
    for (expected, (index, chunk)) in chunks.into_iter().enumerate() {
        if expected != index {
            return Err("Missing draft content chunk".into());
        }
        content.push_str(chunk);
    }
    if content.len() > MAX_SYNCED_DRAFT_BYTES {
        return Err("The draft is too large to sync".into());
    }
    if !serde_json::from_str::<Value>(&content)
        .map_err(display)?
        .is_object()
    {
        return Err("Invalid draft content".into());
    }
    Ok(content)
}

impl std::str::FromStr for EntityType {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "task" => Ok(Self::Task),
            "snippet" => Ok(Self::Snippet),
            "split_inbox" => Ok(Self::SplitInbox),
            "mail_account" => Ok(Self::MailAccount),
            "calendar_account" => Ok(Self::CalendarAccount),
            "calendar_selection" => Ok(Self::CalendarSelection),
            "preferences" => Ok(Self::Preferences),
            "retention" => Ok(Self::Retention),
            "contact" => Ok(Self::Contact),
            "goal" => Ok(Self::Goal),
            "contact_group" => Ok(Self::ContactGroup),
            "scheduled_send_summary" => Ok(Self::ScheduledSendSummary),
            "sender_rule" => Ok(Self::SenderRule),
            "conversation_snooze" => Ok(Self::ConversationSnooze),
            "sender_confirmation" => Ok(Self::SenderConfirmation),
            "signature" => Ok(Self::Signature),
            "signature_defaults" => Ok(Self::SignatureDefaults),
            "draft" => Ok(Self::Draft),
            "note" => Ok(Self::Note),
            "note_attachment" => Ok(Self::NoteAttachment),
            "offered_time_hold" => Ok(Self::OfferedTimeHold),
            "task_attachment" => Ok(Self::TaskAttachment),
            _ => Err("Unknown synchronized entity type".to_string()),
        }
    }
}

/// Whether `period` names one period of `horizon`: `2026` for a year,
/// `2026-H2` for a half, `2026-Q4` for a quarter.
pub fn goal_period_matches(horizon: &str, period: &str) -> bool {
    let bytes = period.as_bytes();
    let year = bytes.len() >= 4 && bytes[..4].iter().all(u8::is_ascii_digit);
    match horizon {
        "year" => year && bytes.len() == 4,
        "half" => {
            year && bytes.len() == 7 && &bytes[4..6] == b"-H" && matches!(bytes[6], b'1' | b'2')
        }
        "quarter" => {
            year && bytes.len() == 7 && &bytes[4..6] == b"-Q" && matches!(bytes[6], b'1'..=b'4')
        }
        _ => false,
    }
}

fn validate_preferences(object: &Map<String, Value>) -> Result<(), String> {
    if let Some(theme) = object.get("theme") {
        if !matches!(theme.as_str(), Some("light" | "dark" | "system")) {
            return Err("The synchronized theme is invalid".to_string());
        }
    }
    if let Some(scale) = object.get("fontScale").and_then(Value::as_i64) {
        if !(80..=140).contains(&scale) {
            return Err("The synchronized font scale is invalid".to_string());
        }
    }
    optional_string(object, "fontFamily", 200)?;
    optional_string(object, "aiModel", 2_048)?;
    optional_string(object, "aiFastModel", 2_048)?;
    optional_string(object, "aiEndpoint", 2_048)?;
    for key in [
        "availabilityPreferences",
        "availabilityProfiles",
        "aiFeatures",
        "calendarColors",
        "writingProfiles",
    ] {
        if let Some(value) = object.get(key) {
            if !value.is_object() {
                return Err(format!("The synchronized {key} must be an object"));
            }
        }
    }
    if let Some(value) = object.get("aiCustomEndpoints") {
        if !value.is_array() {
            return Err("The synchronized aiCustomEndpoints must be an array".to_string());
        }
    }
    for key in ["aiCustomEndpointId", "selectedAccountId"] {
        if let Some(value) = object.get(key) {
            if !matches!(value, Value::Null | Value::String(_)) {
                return Err(format!("The synchronized {key} must be a string or null"));
            }
        }
    }
    for key in [
        "showStarredInbox",
        "markReadOnArchive",
        "markReadOnOpen",
        "markReadOnTrash",
        "showTotalInboxCount",
        "markReadOnSnooze",
        "snoozeReturnsUnread",
        "loadRemoteImages",
    ] {
        if let Some(value) = object.get(key) {
            if !value.is_boolean() {
                return Err(format!("The synchronized {key} must be a boolean"));
            }
        }
    }
    if let Some(value) = object.get("autoReadDelaySeconds") {
        if !value.is_number() {
            return Err("The synchronized autoReadDelaySeconds must be a number".to_string());
        }
    }
    for (key, value) in object
        .iter()
        .filter(|(key, _)| key.starts_with("deviceName:"))
    {
        let device_id = &key["deviceName:".len()..];
        if device_id.len() != 32 || !device_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("A synchronized device name has an invalid device id".to_string());
        }
        if !matches!(value, Value::Null)
            && value
                .as_str()
                .is_none_or(|name| name.trim().is_empty() || name.chars().count() > 60)
        {
            return Err("A synchronized device name is invalid".to_string());
        }
    }
    Ok(())
}

/// Serialized JSON byte length of a field value, matching how the sync
/// envelope measures a snapshot value.
pub fn json_value_bytes(value: &Value) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len())
}

/// The bytes a snippet body takes as a snapshot field value: its JSON encoding.
pub fn snippet_body_bytes(body: &str) -> usize {
    serde_json::to_vec(body).map_or(usize::MAX, |bytes| bytes.len())
}

fn validate_snippet(object: &Map<String, Value>) -> Result<(), String> {
    required_string(object, "name", MAX_SNIPPET_NAME_CHARS)?;
    let body = required_string(object, "body", MAX_SNIPPET_BODY_CHARS)?;
    if snippet_body_bytes(body) > MAX_SNIPPET_BODY_BYTES {
        return Err("The snippet body is too long to sync".into());
    }
    Ok(())
}

/// The bytes a note body takes as a snapshot field value: its JSON encoding.
pub fn note_body_bytes(body: &str) -> usize {
    serde_json::to_vec(body).map_or(usize::MAX, |bytes| bytes.len())
}

/// Whether `value` has the `YYYY-MM-DD` shape of a daily note's date. The
/// app checks that it is a real calendar date as well.
pub fn is_daily_note_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

/// A note: `id`, `title`, and `body` always; `dailyDate` for a daily note,
/// whose id and title follow from its date; `createdAt` for any other note;
/// and `trashed`. Fields this version doesn't know are allowed, so a later
/// version can add one without older devices refusing its notes.
fn validate_note(object: &Map<String, Value>) -> Result<(), String> {
    let id = required_string(object, "id", 128)?;
    let title = required_string(object, "title", MAX_NOTE_TITLE_CHARS)?;
    if title.chars().any(char::is_control) {
        return Err("A note title cannot contain control characters".into());
    }
    let body = object
        .get("body")
        .and_then(Value::as_str)
        .ok_or("A note body must be text")?;
    if note_body_bytes(body) > MAX_NOTE_BODY_BYTES {
        return Err("The note is too long to sync".into());
    }
    match object.get("dailyDate") {
        None | Some(Value::Null) => {
            if id.starts_with(DAILY_NOTE_ID_PREFIX) {
                return Err("A daily note needs its date".into());
            }
        }
        Some(Value::String(date)) => {
            if !is_daily_note_date(date)
                || id.strip_prefix(DAILY_NOTE_ID_PREFIX) != Some(date.as_str())
                || title != date
            {
                return Err("A daily note's id, title, and date must agree".into());
            }
        }
        Some(_) => return Err("dailyDate is invalid".into()),
    }
    optional_string(object, "createdAt", 64)?;
    if !matches!(
        object.get("trashed"),
        None | Some(Value::Null) | Some(Value::Bool(_))
    ) {
        return Err("trashed is invalid".into());
    }
    if !matches!(
        object.get("starred"),
        None | Some(Value::Null) | Some(Value::Bool(_))
    ) {
        return Err("starred is invalid".into());
    }
    if !matches!(
        object.get("excludeFromAi"),
        None | Some(Value::Null) | Some(Value::Bool(_))
    ) {
        return Err("excludeFromAi is invalid".into());
    }
    Ok(())
}

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A note attachment: `id` (32 hex digits), `noteId`, `name`, `mimeType`,
/// `size`, `sha256` of the file, `sealedBy` (the device that sealed its
/// bytes, 32 hex digits), and `index`, the CID of the object listing its
/// sealed parts. Optional `createdAt`. Unknown fields are allowed, as for
/// notes.
fn validate_note_attachment(object: &Map<String, Value>) -> Result<(), String> {
    validate_attachment(
        object,
        "noteId",
        MAX_NOTE_ATTACHMENT_NAME_CHARS,
        MAX_NOTE_ATTACHMENT_BYTES,
    )
}

/// A task attachment: like a note attachment, but owned by a task
/// (`taskId`) and optionally copied from a mail attachment
/// (`sourceMessageId` / `sourceAttachmentId`).
fn validate_task_attachment(object: &Map<String, Value>) -> Result<(), String> {
    validate_attachment(
        object,
        "taskId",
        MAX_TASK_ATTACHMENT_NAME_CHARS,
        MAX_TASK_ATTACHMENT_BYTES,
    )?;
    optional_string(object, "sourceMessageId", 2_048)?;
    optional_string(object, "sourceAttachmentId", 2_048)
}

fn validate_attachment(
    object: &Map<String, Value>,
    owner_key: &str,
    max_name_chars: usize,
    max_bytes: u64,
) -> Result<(), String> {
    let text = |key: &str| object.get(key).and_then(Value::as_str).unwrap_or_default();
    if !is_lower_hex(text("id"), 32) {
        return Err("id is invalid".into());
    }
    required_string(object, owner_key, 128)?;
    if text(owner_key).chars().any(char::is_control) {
        return Err(format!("{owner_key} is invalid").into());
    }
    required_string(object, "name", max_name_chars)?;
    if text("name")
        .chars()
        .any(|c| c.is_control() || c == '/' || c == '\\')
    {
        return Err("name is invalid".into());
    }
    let mime = text("mimeType");
    let mut halves = mime.splitn(2, '/');
    let token = |part: Option<&str>| {
        part.is_some_and(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&byte))
        })
    };
    if mime.len() > 127 || !token(halves.next()) || !token(halves.next()) {
        return Err("mimeType is invalid".into());
    }
    if object
        .get("size")
        .and_then(Value::as_u64)
        .is_none_or(|size| size > max_bytes)
    {
        return Err("size is invalid".into());
    }
    if !is_lower_hex(text("sha256"), 64) {
        return Err("sha256 is invalid".into());
    }
    if !is_lower_hex(text("sealedBy"), 32) {
        return Err("sealedBy is invalid".into());
    }
    let index = text("index");
    if index.is_empty() || index.len() > 128 || !index.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("index is invalid".into());
    }
    optional_string(object, "createdAt", 64)
}

/// An offered-time hold carries references and times only: the account, the
/// conversation, who the times went to, and when. Never the message itself.
fn validate_offered_time_hold(object: &Map<String, Value>) -> Result<(), String> {
    // One atomic field, so a release and a conflict on two devices cannot
    // combine halves of two different records.
    if object.len() != 1 {
        return Err("An offered-time hold contains only a hold".into());
    }
    let hold = object
        .get("hold")
        .and_then(Value::as_object)
        .ok_or("Missing offered-time hold")?;
    if hold.keys().any(|key| {
        ![
            "id",
            "accountId",
            "threadId",
            "sentMessageId",
            "recipients",
            "start",
            "end",
            "offeredAt",
            "expiresAt",
            "releasedAt",
            "releaseReason",
            "conflict",
        ]
        .contains(&key.as_str())
    }) {
        return Err("Unknown offered-time hold detail".into());
    }
    required_string(hold, "id", 2048)?;
    required_string(hold, "accountId", 320)?;
    for field in ["threadId", "sentMessageId"] {
        optional_string(hold, field, 2048)?;
    }
    if !hold.get("threadId").is_some_and(Value::is_string)
        && !hold.get("sentMessageId").is_some_and(Value::is_string)
    {
        return Err("An offered-time hold needs its conversation".into());
    }
    for field in ["start", "end", "offeredAt", "expiresAt"] {
        required_string(hold, field, 64)?;
    }
    optional_string(hold, "releasedAt", 64)?;
    if !matches!(hold.get("releaseReason"), None | Some(Value::Null)) {
        enum_string(hold, "releaseReason", &["booked", "manual"])?;
    }
    let recipients = hold
        .get("recipients")
        .and_then(Value::as_array)
        .ok_or("Missing offered-time hold recipients")?;
    if recipients.len() > MAX_OFFERED_TIME_HOLD_RECIPIENTS {
        return Err("Too many offered-time hold recipients".into());
    }
    for recipient in recipients {
        let recipient = recipient
            .as_object()
            .ok_or("Invalid offered-time hold recipient")?;
        if recipient
            .keys()
            .any(|key| !["email", "name"].contains(&key.as_str()))
        {
            return Err("Unknown offered-time hold recipient detail".into());
        }
        required_string(recipient, "email", 320)?;
        optional_string(recipient, "name", 200)?;
    }
    match hold.get("conflict") {
        None | Some(Value::Null) => {}
        Some(Value::Object(conflict)) => {
            if conflict
                .keys()
                .any(|key| !["title", "start", "end"].contains(&key.as_str()))
            {
                return Err("Unknown offered-time hold conflict detail".into());
            }
            optional_string(
                conflict,
                "title",
                MAX_OFFERED_TIME_HOLD_CONFLICT_TITLE_CHARS,
            )?;
            if !conflict.get("title").is_some_and(Value::is_string) {
                return Err("title is invalid".into());
            }
            for field in ["start", "end"] {
                required_string(conflict, field, 64)?;
            }
        }
        Some(_) => return Err("Invalid offered-time hold conflict".into()),
    }
    Ok(())
}

fn validate_task(object: &Map<String, Value>) -> Result<(), String> {
    required_string(object, "title", 240)?;
    enum_string(object, "kind", &["action", "follow_up", "waiting_for"])?;
    enum_string(object, "dueKind", &["none", "date", "datetime"])?;
    enum_string(
        object,
        "status",
        &["open", "in_progress", "completed", "cancelled"],
    )?;
    optional_string(object, "notes", 8_000)?;
    optional_string(object, "evidenceText", 4_000)?;
    optional_string(object, "goalId", 128)?;
    // The task's place in its board column: a number, or null
    // for unplaced; absent from tasks written before it existed.
    if object
        .get("boardRank")
        .is_some_and(|rank| !rank.is_null() && !rank.is_number())
    {
        return Err("boardRank is invalid".into());
    }
    // A record of the message that finished the task (its subject and up to
    // twenty recipients): bounded, and
    // absent from tasks written before it existed.
    if let Some(record) = object
        .get("completedByEmail")
        .filter(|value| !value.is_null())
    {
        if !record.is_object() || record.to_string().len() > 8_000 {
            return Err("completedByEmail must be a small object".into());
        }
    }
    Ok(())
}

fn validate_signature_defaults(object: &Map<String, Value>) -> Result<(), String> {
    if object.keys().any(|key| {
        ![
            "id",
            "account",
            "address",
            "newSignatureId",
            "replySignatureId",
        ]
        .contains(&key.as_str())
    }) {
        return Err("Unknown signature defaults field".into());
    }
    let id = required_string(object, "id", 320)?;
    if !id
        .strip_prefix("signature-default:")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|ch| ch.is_ascii_hexdigit()))
    {
        return Err("Invalid signature defaults identity".into());
    }
    let account = required_string(object, "account", 320)?;
    let address = object
        .get("address")
        .and_then(Value::as_str)
        .ok_or("Signature address must be a string")?;
    if !account.contains('@')
        || account.chars().any(char::is_control)
        || address.len() > 320
        || (!address.is_empty()
            && (!address.contains('@') || address.chars().any(char::is_control)))
    {
        return Err("Invalid signature address".into());
    }
    for field in ["newSignatureId", "replySignatureId"] {
        // A cleared replica field projects as absence. Both it
        // and an explicit JSON null mean No Signature.
        if !matches!(object.get(field), None | Some(Value::Null)) {
            required_string(object, field, 128)?;
        }
    }
    Ok(())
}

fn validate_sender_confirmation(object: &Map<String, Value>) -> Result<(), String> {
    // One atomic field prevents concurrent confirmations from
    // combining authentication evidence with another pattern.
    if object.len() != 1 {
        return Err("Unknown sender confirmation field".into());
    }
    let pattern = object
        .get("pattern")
        .and_then(Value::as_object)
        .ok_or("Missing sender confirmation")?;
    if pattern.keys().any(|key| {
        ![
            "id",
            "accountId",
            "requester",
            "senderEmail",
            "replyTo",
            "linkOrigins",
            "authenticated",
            "sourceMessageId",
            "confirmedAt",
        ]
        .contains(&key.as_str())
    }) {
        return Err("Unknown sender confirmation detail".into());
    }
    for field in [
        "id",
        "accountId",
        "requester",
        "senderEmail",
        "sourceMessageId",
        "confirmedAt",
    ] {
        required_string(pattern, field, 2048)?;
    }
    if !matches!(
        pattern.get("replyTo"),
        Some(Value::Null) | Some(Value::String(_))
    ) || !pattern.get("authenticated").is_some_and(Value::is_boolean)
    {
        return Err("Invalid sender confirmation evidence".into());
    }
    let origins = pattern
        .get("linkOrigins")
        .and_then(Value::as_array)
        .ok_or("Missing link origins")?;
    if origins.len() > MAX_SENDER_CONFIRMATION_ORIGINS
        || origins.iter().any(|origin| !origin.is_string())
    {
        return Err("Invalid link origins".into());
    }
    Ok(())
}

fn validate_conversation_snooze(object: &Map<String, Value>) -> Result<(), String> {
    if object.len() != 1 {
        return Err("A snooze contains only a schedule".into());
    }
    let schedule = object
        .get("schedule")
        .and_then(Value::as_object)
        .ok_or("Missing snooze schedule")?;
    if schedule.keys().any(|key| {
        ![
            "id",
            "accountId",
            "providerThreadId",
            "until",
            "state",
            "messageIds",
            "references",
        ]
        .contains(&key.as_str())
    }) {
        return Err("Unknown snooze detail".into());
    }
    for field in ["id", "accountId", "providerThreadId"] {
        required_string(schedule, field, 2048)?;
    }
    enum_string(schedule, "state", &["active", "returned", "cancelled"])?;
    match schedule.get("until") {
        Some(Value::String(value)) if value.len() <= 64 => {}
        _ => return Err("Invalid snooze return time".into()),
    }
    if let Some(references) = schedule.get("references") {
        let references = references.as_array().ok_or("Invalid snooze references")?;
        if references.iter().any(|reference| {
            reference.as_str().is_none_or(|value| {
                value.len() > 2048 || !value.is_ascii() || value.chars().any(char::is_control)
            })
        }) {
            return Err("Invalid snooze reference".into());
        }
    }
    let ids = schedule
        .get("messageIds")
        .and_then(Value::as_array)
        .ok_or("Missing snooze message references")?;
    if ids.iter().any(|id| {
        id.as_str()
            .is_none_or(|id| id.is_empty() || id.len() > 2048)
    }) {
        return Err("Invalid snooze message reference".into());
    }
    Ok(())
}

fn validate_calendar_selection(object: &Map<String, Value>) -> Result<(), String> {
    required_string(object, "accountId", 320)?;
    for field in ["calendarIds", "availabilityCalendarIds"] {
        if field == "availabilityCalendarIds" && !object.contains_key(field) {
            continue;
        }
        let values = object
            .get(field)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{field} must be an array"))?;
        if values.len() > 500
            || values
                .iter()
                .any(|value| value.as_str().is_none_or(|value| value.len() > 1_000))
        {
            return Err(format!("{field} is invalid"));
        }
    }
    Ok(())
}

fn validate_goal(object: &Map<String, Value>) -> Result<(), String> {
    required_string(object, "title", 240)?;
    required_string(object, "accountId", 320)?;
    enum_string(object, "status", &["active", "achieved", "dropped"])?;
    let horizon = object
        .get("horizon")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let period = object
        .get("period")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !goal_period_matches(horizon, period) {
        return Err("The goal horizon or period is invalid".to_string());
    }
    optional_string(object, "notes", 8_000)?;
    optional_string(object, "parentGoalId", 128)?;
    Ok(())
}

fn validate_contact_group(object: &Map<String, Value>) -> Result<(), String> {
    optional_string(object, "id", 128)?;
    required_string(object, "name", 100)?;
    optional_string(object, "createdAt", 64)?;
    // Length and type only, never the id vocabulary: a newer
    // build's new color or icon id must not make this build
    // reject the record (the projection stores it as unset).
    optional_string(object, "color", 32)?;
    optional_string(object, "icon", 32)?;
    let mut members = 0;
    for (field, value) in object
        .iter()
        .filter(|(field, _)| field.starts_with(CONTACT_GROUP_MEMBER_PREFIX))
    {
        let contact_id = &field[CONTACT_GROUP_MEMBER_PREFIX.len()..];
        if contact_id.is_empty() || contact_id.len() > 128 {
            return Err("A contact group member id is invalid".to_string());
        }
        match value {
            Value::Bool(true) => members += 1,
            Value::Null => {}
            _ => return Err("A contact group member is invalid".to_string()),
        }
    }
    if members > MAX_CONTACT_GROUP_MEMBERS {
        return Err("The contact group has too many members".to_string());
    }
    Ok(())
}

fn validate_contact(object: &Map<String, Value>) -> Result<(), String> {
    required_string(object, "id", 128)?;
    optional_string(object, "displayName", 200)?;
    optional_string(object, "role", 200)?;
    optional_string(object, "company", 200)?;
    optional_string(object, "phone", 64)?;
    optional_string(object, "location", 200)?;
    optional_string(object, "bio", 4_000)?;
    optional_string(object, "notes", 8_000)?;
    optional_string(object, "photoData", 90_000)?;
    let addresses = object
        .get("addresses")
        .and_then(Value::as_array)
        .ok_or_else(|| "addresses must be an array".to_string())?;
    if addresses.is_empty()
        || addresses.len() > 100
        || addresses.iter().any(|value| {
            value
                .as_str()
                .is_none_or(|email| email.len() > 320 || !email.contains('@'))
        })
    {
        return Err("addresses are invalid".to_string());
    }
    let links = object
        .get("links")
        .and_then(Value::as_array)
        .ok_or_else(|| "links must be an array".to_string())?;
    if links.len() > 20
        || links.iter().any(|value| {
            value
                .as_str()
                .is_none_or(|link| link.len() > 2_048 || !link.starts_with("https://"))
        })
    {
        return Err("links are invalid".to_string());
    }
    Ok(())
}

fn required_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<&'a str, String> {
    let value = object.get(key).and_then(Value::as_str).unwrap_or_default();
    if value.trim().is_empty() || value.chars().count() > max {
        return Err(format!("{key} is invalid"));
    }
    Ok(value)
}

fn optional_string(object: &Map<String, Value>, key: &str, max: usize) -> Result<(), String> {
    if let Some(value) = object.get(key) {
        if !value.is_null()
            && value
                .as_str()
                .is_none_or(|value| value.chars().count() > max)
        {
            return Err(format!("{key} is invalid"));
        }
    }
    Ok(())
}

fn enum_string(object: &Map<String, Value>, key: &str, values: &[&str]) -> Result<(), String> {
    let value = object.get(key).and_then(Value::as_str).unwrap_or_default();
    if !values.contains(&value) {
        return Err(format!("{key} is invalid"));
    }
    Ok(())
}

fn display(value: impl std::fmt::Display) -> String {
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn signature_payloads_are_bounded_and_reject_unrelated_data() {
        let valid = json!({"id":"work", "name":"Work", "html":"<p>Regards</p>", "text":"Regards"});
        assert!(EntityType::Signature.validate_payload(&valid).is_ok());
        for length in [
            MAX_SIGNATURE_HTML_BYTES - 1,
            MAX_SIGNATURE_HTML_BYTES,
            MAX_SIGNATURE_HTML_BYTES + 1,
        ] {
            let mut value = valid.clone();
            value["html"] = json!("x".repeat(length));
            assert_eq!(
                EntityType::Signature.validate_payload(&value).is_ok(),
                length <= MAX_SIGNATURE_HTML_BYTES
            );
        }
        for length in [
            MAX_SIGNATURE_TEXT_BYTES - 1,
            MAX_SIGNATURE_TEXT_BYTES,
            MAX_SIGNATURE_TEXT_BYTES + 1,
        ] {
            let mut value = valid.clone();
            value["text"] = json!("x".repeat(length));
            assert_eq!(
                EntityType::Signature.validate_payload(&value).is_ok(),
                length <= MAX_SIGNATURE_TEXT_BYTES
            );
        }
        let mut unicode = valid.clone();
        unicode["html"] = json!("é".repeat(MAX_SIGNATURE_HTML_BYTES / 2 + 1));
        assert!(EntityType::Signature.validate_payload(&unicode).is_err());
        let mut long_id = valid.clone();
        long_id["id"] = json!("é".repeat(65));
        assert!(EntityType::Signature.validate_payload(&long_id).is_err());
        let mut secret = valid;
        secret["credentials"] = json!("must stay local");
        assert!(EntityType::Signature.validate_payload(&secret).is_err());
        let defaults = json!({"id":format!("signature-default:{}", "a".repeat(64)), "account":"me@example.com", "address":"alias@example.com", "newSignatureId":"work", "replySignatureId":null});
        assert!(EntityType::SignatureDefaults
            .validate_payload(&defaults)
            .is_ok());
        let mut cleared = defaults.clone();
        cleared.as_object_mut().unwrap().remove("replySignatureId");
        assert!(EntityType::SignatureDefaults
            .validate_payload(&cleared)
            .is_ok());
        for field in ["id", "account", "address", "newSignatureId"] {
            let mut invalid = defaults.clone();
            invalid[field] = json!("bad");
            if field == "newSignatureId" {
                invalid[field] = json!(42);
            }
            assert!(
                EntityType::SignatureDefaults
                    .validate_payload(&invalid)
                    .is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn draft_payloads_are_hash_addressed_bounded_chunks() {
        let hash = "a".repeat(64);
        let draft = |content: &str| json!({"id": "draft-1", "contentHash": hash, format!("content:{hash}:0"): content});
        assert_eq!(
            draft_content(&draft("{\"subject\":\"Hi\"}")).unwrap(),
            "{\"subject\":\"Hi\"}"
        );
        assert!(EntityType::Draft.validate_payload(&draft("{}")).is_ok());
        let mut split = json!({"id": "draft-1", "contentHash": hash});
        split[format!("content:{hash}:0")] = json!("{\"a\":");
        split[format!("content:{hash}:1")] = json!("1}");
        assert_eq!(draft_content(&split).unwrap(), "{\"a\":1}");
        let mut gap = split.clone();
        gap.as_object_mut()
            .unwrap()
            .remove(&format!("content:{hash}:0"));
        assert!(draft_content(&gap).is_err());
        let mut other_version = split.clone();
        other_version[format!("content:{}:0", "b".repeat(64))] = json!("x");
        assert!(
            draft_content(&other_version).is_err(),
            "only the named version's chunks are read"
        );
        let mut extra = draft("{}");
        extra["body"] = json!("must live in content");
        assert!(EntityType::Draft.validate_payload(&extra).is_err());
        assert!(EntityType::Draft.validate_payload(&draft("[]")).is_err());
        assert!(EntityType::Draft
            .validate_payload(&draft("not json"))
            .is_err());
        let mut short = draft("{}");
        short["contentHash"] = json!("abc");
        assert!(EntityType::Draft.validate_payload(&short).is_err());
        for length in [
            MAX_SYNCED_DRAFT_BYTES - 1,
            MAX_SYNCED_DRAFT_BYTES,
            MAX_SYNCED_DRAFT_BYTES + 1,
        ] {
            let body = "x".repeat(length - "{\"b\":\"\"}".len());
            let content = format!("{{\"b\":\"{body}\"}}");
            assert_eq!(content.len(), length);
            let mut value = json!({"id": "draft-1", "contentHash": hash});
            for (index, chunk) in content.as_bytes().chunks(60_000).enumerate() {
                value[format!("content:{hash}:{index}")] =
                    json!(std::str::from_utf8(chunk).unwrap());
            }
            assert_eq!(
                EntityType::Draft.validate_payload(&value).is_ok(),
                length <= MAX_SYNCED_DRAFT_BYTES,
                "{length}"
            );
        }
    }

    #[test]
    fn every_entity_type_parses_back_from_its_stored_name() {
        // Adding a variant fails to compile here until it is listed below.
        let listed = |entity_type: EntityType| match entity_type {
            EntityType::Task
            | EntityType::Snippet
            | EntityType::SplitInbox
            | EntityType::MailAccount
            | EntityType::CalendarAccount
            | EntityType::CalendarSelection
            | EntityType::Preferences
            | EntityType::Retention
            | EntityType::Contact
            | EntityType::Goal
            | EntityType::ContactGroup
            | EntityType::ScheduledSendSummary
            | EntityType::SenderRule
            | EntityType::Signature
            | EntityType::SignatureDefaults
            | EntityType::Draft
            | EntityType::SenderConfirmation
            | EntityType::ConversationSnooze
            | EntityType::Note
            | EntityType::NoteAttachment
            | EntityType::OfferedTimeHold
            | EntityType::TaskAttachment => entity_type,
        };
        for entity_type in [
            EntityType::Task,
            EntityType::Snippet,
            EntityType::SplitInbox,
            EntityType::MailAccount,
            EntityType::CalendarAccount,
            EntityType::CalendarSelection,
            EntityType::Preferences,
            EntityType::Retention,
            EntityType::Contact,
            EntityType::Goal,
            EntityType::ContactGroup,
            EntityType::ScheduledSendSummary,
            EntityType::SenderRule,
            EntityType::Signature,
            EntityType::SignatureDefaults,
            EntityType::Draft,
            EntityType::SenderConfirmation,
            EntityType::ConversationSnooze,
            EntityType::Note,
            EntityType::NoteAttachment,
            EntityType::OfferedTimeHold,
            EntityType::TaskAttachment,
        ] {
            let entity_type = listed(entity_type);
            assert_eq!(entity_type.as_str().parse::<EntityType>(), Ok(entity_type));
        }
        assert!("unknown".parse::<EntityType>().is_err());
    }

    #[test]
    fn validates_task_contract_and_rejects_unknown_status() {
        let valid = json!({
            "title": "Follow up",
            "kind": "follow_up",
            "dueKind": "none",
            "status": "open"
        });
        assert!(EntityType::Task.validate_payload(&valid).is_ok());
        let invalid =
            json!({ "title": "x", "kind": "action", "dueKind": "none", "status": "lost" });
        assert!(EntityType::Task.validate_payload(&invalid).is_err());
    }

    #[test]
    fn calendar_availability_selection_is_optional_and_bounded() {
        let old = serde_json::json!({"accountId":"me@example.com","calendarIds":["primary"]});
        assert!(EntityType::CalendarSelection.validate_payload(&old).is_ok());
        for count in [499, 500, 501] {
            let mut value = old.clone();
            value["availabilityCalendarIds"] = serde_json::json!(vec!["calendar"; count]);
            assert_eq!(
                EntityType::CalendarSelection
                    .validate_payload(&value)
                    .is_ok(),
                count <= 500
            );
        }
        for value in [
            serde_json::json!(null),
            serde_json::json!([1]),
            serde_json::json!(["x".repeat(1001)]),
        ] {
            let mut payload = old.clone();
            payload["availabilityCalendarIds"] = value;
            assert!(EntityType::CalendarSelection
                .validate_payload(&payload)
                .is_err());
        }
    }

    #[test]
    fn mail_account_nicknames_are_optional_and_validated() {
        let mut account = json!({"email":"you@example.com","provider":"gmail","color":"#123456"});
        EntityType::MailAccount.validate_payload(&account).unwrap();
        for nickname in [Value::Null, json!("Work"), json!("é".repeat(200))] {
            account["nickname"] = nickname;
            EntityType::MailAccount.validate_payload(&account).unwrap();
        }
        for nickname in [
            json!("é".repeat(201)),
            json!("Work\nPersonal"),
            json!("  "),
            json!(42),
        ] {
            account["nickname"] = nickname;
            assert!(EntityType::MailAccount.validate_payload(&account).is_err());
        }
    }

    #[test]
    fn accepts_in_progress_tasks_and_an_optional_goal_link() {
        let in_progress = json!({ "title": "Draft", "kind": "action", "dueKind": "none", "status": "in_progress" });
        assert!(EntityType::Task.validate_payload(&in_progress).is_ok());
        // Payloads from versions before goals have no goalId at all.
        let linked = json!({ "title": "Draft", "kind": "action", "dueKind": "none", "status": "open", "goalId": "goal-1" });
        assert!(EntityType::Task.validate_payload(&linked).is_ok());
        let unlinked = json!({ "title": "Draft", "kind": "action", "dueKind": "none", "status": "open", "goalId": null });
        assert!(EntityType::Task.validate_payload(&unlinked).is_ok());
        let oversized = json!({ "title": "Draft", "kind": "action", "dueKind": "none", "status": "open", "goalId": "g".repeat(129) });
        assert!(EntityType::Task.validate_payload(&oversized).is_err());
    }

    #[test]
    fn accepts_an_optional_numeric_board_rank() {
        let task = |rank: Option<Value>| {
            let mut task =
                json!({ "title": "Draft", "kind": "action", "dueKind": "none", "status": "open" });
            if let Some(rank) = rank {
                task["boardRank"] = rank;
            }
            task
        };
        // Payloads from versions before board ranks have no boardRank at all.
        assert!(EntityType::Task.validate_payload(&task(None)).is_ok());
        assert!(EntityType::Task
            .validate_payload(&task(Some(Value::Null)))
            .is_ok());
        assert!(EntityType::Task
            .validate_payload(&task(Some(json!(1536.5))))
            .is_ok());
        assert!(EntityType::Task
            .validate_payload(&task(Some(json!(-1024))))
            .is_ok());
        assert!(EntityType::Task
            .validate_payload(&task(Some(json!("1024"))))
            .is_err());
        assert!(EntityType::Task
            .validate_payload(&task(Some(json!({ "rank": 1 }))))
            .is_err());
    }

    #[test]
    fn accepts_a_small_record_of_the_email_that_finished_a_task() {
        let task = |record: Value| json!({ "title": "Send it", "kind": "action", "dueKind": "none", "status": "completed", "completedByEmail": record });
        let record = json!({ "accountId": "a@example.com", "subject": "Hello", "sentAt": 1, "messageId": "m" });
        assert!(EntityType::Task.validate_payload(&task(record)).is_ok());
        assert!(EntityType::Task
            .validate_payload(&task(Value::Null))
            .is_ok());
        assert!(EntityType::Task
            .validate_payload(&task(json!("text")))
            .is_err());
        assert!(EntityType::Task
            .validate_payload(&task(json!({ "subject": "s".repeat(8_000) })))
            .is_err());
    }

    #[test]
    fn validates_goal_contract() {
        let valid = json!({
            "id": "goal-1", "accountId": "you@example.com", "title": "Ship the IMAP provider",
            "horizon": "quarter", "period": "2026-Q4", "status": "active", "notes": null, "parentGoalId": null
        });
        assert!(EntityType::Goal.validate_payload(&valid).is_ok());
        for (field, value) in [
            ("title", json!(" ")),
            ("accountId", json!(null)),
            ("status", json!("done")),
            ("horizon", json!("month")),
            ("period", json!("2026-H2")),
            ("notes", json!("x".repeat(8_001))),
            ("parentGoalId", json!(7)),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            assert!(
                EntityType::Goal.validate_payload(&invalid).is_err(),
                "{field} should be rejected"
            );
        }
    }

    #[test]
    fn goal_periods_match_their_horizon() {
        assert!(goal_period_matches("year", "2026"));
        assert!(goal_period_matches("half", "2026-H1"));
        assert!(goal_period_matches("half", "2026-H2"));
        assert!(goal_period_matches("quarter", "2026-Q1"));
        assert!(goal_period_matches("quarter", "2026-Q4"));
        for (horizon, period) in [
            ("year", "26"),
            ("year", "2026-Q1"),
            ("half", "2026-H0"),
            ("half", "2026-H3"),
            ("quarter", "2026-Q0"),
            ("quarter", "2026-Q5"),
            ("quarter", "2026-q4"),
            ("quarter", "20x6-Q4"),
            ("week", "2026"),
        ] {
            assert!(!goal_period_matches(horizon, period), "{horizon} {period}");
        }
    }

    #[test]
    fn validates_contact_group_contract_and_bounded_membership() {
        let valid = json!({"id": "group-1", "name": "Board", "createdAt": "2026-10-07T00:00:00Z", "member:contact:a": true, "member:contact:b": null});
        assert!(EntityType::ContactGroup.validate_payload(&valid).is_ok());
        let mut styled = valid.clone();
        styled["color"] = json!("teal");
        styled["icon"] = json!("briefcase");
        assert!(EntityType::ContactGroup.validate_payload(&styled).is_ok());
        // Newer builds' ids pass too: this checks length and type only.
        styled["color"] = json!("mint");
        styled["icon"] = json!("sparkle");
        assert!(EntityType::ContactGroup.validate_payload(&styled).is_ok());
        for (field, value) in [
            ("name", json!(" ")),
            ("name", json!("x".repeat(101))),
            ("member:contact:a", json!(false)),
            ("member:contact:a", json!("yes")),
            ("member:", json!(true)),
            ("id", json!(7)),
            ("color", json!(7)),
            ("color", json!("x".repeat(33))),
            ("icon", json!(7)),
            ("icon", json!("x".repeat(33))),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            assert!(
                EntityType::ContactGroup.validate_payload(&invalid).is_err(),
                "{field} should be rejected"
            );
        }
        let mut at_limit = json!({"name": "Everyone"});
        for index in 0..MAX_CONTACT_GROUP_MEMBERS {
            at_limit[format!("member:contact:{index}")] = json!(true);
        }
        assert!(EntityType::ContactGroup.validate_payload(&at_limit).is_ok());
        // Removed members (null) don't count toward the limit.
        at_limit["member:contact:removed"] = json!(null);
        assert!(EntityType::ContactGroup.validate_payload(&at_limit).is_ok());
        at_limit["member:contact:one-more"] = json!(true);
        assert!(EntityType::ContactGroup
            .validate_payload(&at_limit)
            .is_err());
    }

    #[test]
    fn validates_contact_sync_payload_and_bounded_photo() {
        let valid = json!({"id":"contact:jane@example.com","displayName":"Jane","role":null,"company":null,"phone":"+1 555-123-4567","location":null,"bio":null,"notes":null,"links":[],"photoData":null,"favorite":false,"addresses":["jane@example.com"],"sentCount":0,"receivedCount":0,"lastInteractedAt":null});
        assert!(EntityType::Contact.validate_payload(&valid).is_ok());
        let mut exact_phone = valid.clone();
        exact_phone["phone"] = json!("1".repeat(64));
        assert!(EntityType::Contact.validate_payload(&exact_phone).is_ok());
        let mut long_phone = valid.clone();
        long_phone["phone"] = json!("1".repeat(65));
        assert!(EntityType::Contact.validate_payload(&long_phone).is_err());
        let mut invalid = valid.clone();
        invalid["addresses"] = json!([]);
        assert!(EntityType::Contact.validate_payload(&invalid).is_err());
        invalid = valid;
        invalid["photoData"] = json!("x".repeat(90_001));
        assert!(EntityType::Contact.validate_payload(&invalid).is_err());
    }
    #[test]
    fn calendar_account_provider_is_optional_short_text() {
        let with_provider = json!({"email": "you@example.com", "provider": "microsoft"});
        assert!(EntityType::CalendarAccount
            .validate_payload(&with_provider)
            .is_ok());
        // Devices from before providers existed send no provider.
        let without = json!({"email": "you@example.com"});
        assert!(EntityType::CalendarAccount
            .validate_payload(&without)
            .is_ok());
        let null_provider = json!({"email": "you@example.com", "provider": null});
        assert!(EntityType::CalendarAccount
            .validate_payload(&null_provider)
            .is_ok());
        for bad in [
            json!({"email": "you@example.com", "provider": 42}),
            json!({"email": "you@example.com", "provider": "x".repeat(41)}),
        ] {
            assert!(
                EntityType::CalendarAccount.validate_payload(&bad).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn sender_confirmation_contract_preserves_atomic_evidence_and_bounds_origins() {
        let valid = serde_json::json!({"pattern": {
            "id":"sender-confirmation:abc", "accountId":"you@example.com", "requester":"ana@partner.example",
            "senderEmail":"requests@service.example", "replyTo":"ana@partner.example", "linkOrigins":[],
            "authenticated":false, "sourceMessageId":"message", "confirmedAt":"2026-10-26T12:00:00Z"
        }});
        for count in [
            MAX_SENDER_CONFIRMATION_ORIGINS - 1,
            MAX_SENDER_CONFIRMATION_ORIGINS,
            MAX_SENDER_CONFIRMATION_ORIGINS + 1,
        ] {
            let mut value = valid.clone();
            value["pattern"]["linkOrigins"] =
                serde_json::json!(vec!["https://service.example"; count]);
            assert_eq!(
                EntityType::SenderConfirmation
                    .validate_payload(&value)
                    .is_ok(),
                count <= MAX_SENDER_CONFIRMATION_ORIGINS
            );
        }
        let mut extra = valid.clone();
        extra["token"] = serde_json::json!("secret");
        assert!(EntityType::SenderConfirmation
            .validate_payload(&extra)
            .is_err());
        for field in [
            "authenticated",
            "requester",
            "sourceMessageId",
            "linkOrigins",
        ] {
            let mut missing = valid.clone();
            missing["pattern"].as_object_mut().unwrap().remove(field);
            assert!(
                EntityType::SenderConfirmation
                    .validate_payload(&missing)
                    .is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn sender_rule_contract_allows_mutes_and_address_blocks() {
        let valid = json!({
            "id": "rule-1",
            "accountId": "you@example.com",
            "matchKind": "address",
            "matchValue": "news@launch.example",
            "action": "mute",
            "createdAt": "2026-10-14T00:00:00Z",
        });
        assert!(EntityType::SenderRule.validate_payload(&valid).is_ok());
        let mut block = valid.clone();
        block["action"] = json!("block");
        assert!(EntityType::SenderRule.validate_payload(&block).is_ok());
        block["matchKind"] = json!("domain");
        block["matchValue"] = json!("launch.example");
        assert!(
            EntityType::SenderRule.validate_payload(&block).is_err(),
            "a block names one address"
        );
        for (field, value) in [
            ("matchKind", json!("pattern")),
            ("action", json!("delete")),
            ("matchValue", json!("")),
            ("accountId", json!(null)),
            ("createdAt", json!(7)),
        ] {
            let mut bad = valid.clone();
            bad[field] = value;
            assert!(
                EntityType::SenderRule.validate_payload(&bad).is_err(),
                "{field}"
            );
        }
        // A build from before mute rules cannot decode the new type, so it
        // never merges a snapshot partially (see docs/cross-device-sync.md).
        #[derive(Deserialize, Debug)]
        #[serde(rename_all = "snake_case")]
        enum PreviousType {
            Task,
            Snippet,
            SplitInbox,
            MailAccount,
            CalendarAccount,
            CalendarSelection,
            Preferences,
            Retention,
            Contact,
            Goal,
            ContactGroup,
            ScheduledSendSummary,
        }
        assert!(serde_json::from_str::<PreviousType>("\"sender_rule\"").is_err());
        assert!(serde_json::from_str::<PreviousType>("\"scheduled_send_summary\"").is_ok());
    }

    #[test]
    fn scheduled_summary_allowlist_rejects_content_credentials_and_invalid_reports() {
        let report = ScheduledSendReport {
            operation_id: "00000000-0000-4000-8000-000000000001".into(),
            owner_installation_id: "00000000-0000-4000-8000-000000000002".into(),
            owner_sync_device_id: None,
            owner_name_at_creation: "MacBook".into(),
            account: "me@example.com".into(),
            subject: "Hello".into(),
            scheduled_at: 1_800_000_000_000,
            time_zone: "America/New_York".into(),
            state: "scheduled".into(),
            blocked_reason: None,
            report_revision: 1,
            status_changed_at: 1_700_000_000_000,
        };
        let valid = json!({"report":report});
        assert!(EntityType::ScheduledSendSummary
            .validate_payload(&valid)
            .is_ok());
        for field in [
            "body",
            "bodyHtml",
            "to",
            "bcc",
            "raw",
            "attachments",
            "token",
            "error",
        ] {
            let mut bad = valid.clone();
            bad["report"][field] = json!("private");
            assert!(EntityType::ScheduledSendSummary
                .validate_payload(&bad)
                .is_err());
            let mut bad = valid.clone();
            bad[field] = json!("private");
            assert!(EntityType::ScheduledSendSummary
                .validate_payload(&bad)
                .is_err());
        }
        for (field, value) in [
            ("scheduledAt", json!(-1)),
            ("state", json!("resend")),
            ("reportRevision", json!(0)),
            ("timeZone", json!("unknown")),
            ("ownerInstallationId", json!("")),
            ("blockedReason", json!("server error with secret")),
        ] {
            let mut bad = valid.clone();
            bad["report"][field] = value;
            assert!(
                EntityType::ScheduledSendSummary
                    .validate_payload(&bad)
                    .is_err(),
                "{field}"
            );
        }
        // An old vocabulary rejects the new variant; snapshots cannot partially decode.
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum PreviousType {
            Task,
            Snippet,
            SplitInbox,
            MailAccount,
            CalendarAccount,
            CalendarSelection,
            Preferences,
            Retention,
            Contact,
            Goal,
            ContactGroup,
        }
        assert!(serde_json::from_str::<PreviousType>("\"scheduled_send_summary\"").is_err());
        assert!(serde_json::from_str::<EntityType>("\"task\"").is_ok());
    }
}

/// Read-only metadata. No recipient, MIME, attachment, credential or raw error fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduledSendReport {
    pub operation_id: String,
    pub owner_installation_id: String,
    pub owner_sync_device_id: Option<String>,
    pub owner_name_at_creation: String,
    pub account: String,
    pub subject: String,
    pub scheduled_at: i64,
    pub time_zone: String,
    pub state: String,
    pub blocked_reason: Option<String>,
    pub report_revision: i64,
    pub status_changed_at: i64,
}

impl ScheduledSendReport {
    pub fn entity_id(&self) -> String {
        format!("{}:{}", self.owner_installation_id, self.operation_id)
    }
    pub fn validate(&self) -> Result<(), String> {
        let uuid = |v: &str| {
            v.len() == 36
                && v.bytes().enumerate().all(|(i, b)| {
                    if [8, 13, 18, 23].contains(&i) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        };
        if !uuid(&self.operation_id)
            || !uuid(&self.owner_installation_id)
            || self
                .owner_sync_device_id
                .as_ref()
                .is_some_and(|v| v.len() != 32 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
            || self.owner_name_at_creation.trim().is_empty()
            || self.owner_name_at_creation.chars().count() > 60
            || self.account.is_empty()
            || self.account.len() > 320
            || !self.account.contains('@')
            || self.account.contains(['\r', '\n'])
            || self.subject.chars().count() > 998
            || self.time_zone.parse::<chrono_tz::Tz>().is_err()
            || !(0..=253402300799999).contains(&self.scheduled_at)
            || !(0..=253402300799999).contains(&self.status_changed_at)
            || self.report_revision < 1
            || ![
                "scheduled",
                "overdue",
                "undo_pending",
                "ready",
                "sending",
                "sent",
                "failed",
                "uncertain",
                "unverifiable",
                "canceled",
            ]
            .contains(&self.state.as_str())
            || self.blocked_reason.as_ref().is_some_and(|v| {
                ![
                    "authorization",
                    "owner_unavailable",
                    "account_disconnected",
                    "provider_unavailable",
                ]
                .contains(&v.as_str())
            })
        {
            return Err("Invalid scheduled-send report".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod snooze_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn snooze_snapshots_accept_workflow_references_and_reject_content_and_search_injection() {
        let valid = json!({"schedule": {"id": "me@example.com:thread", "accountId": "me@example.com", "providerThreadId": "thread", "until": "2099-01-01T09:00:00Z", "state": "active", "messageIds": ["message"], "references": ["message@example.com"]}});
        assert!(EntityType::ConversationSnooze
            .validate_payload(&valid)
            .is_ok());
        let mut preceding = valid.clone();
        preceding["schedule"]
            .as_object_mut()
            .unwrap()
            .remove("references");
        assert!(EntityType::ConversationSnooze
            .validate_payload(&preceding)
            .is_ok());
        for key in ["body", "subject", "accessToken", "apiKey"] {
            let mut extra = valid.clone();
            extra["schedule"][key] = json!("private");
            assert!(EntityType::ConversationSnooze
                .validate_payload(&extra)
                .is_err());
        }
        let mut injected = valid;
        injected["schedule"]["references"] = json!(["x\r\nSTORE 1 +FLAGS \\Deleted"]);
        assert!(EntityType::ConversationSnooze
            .validate_payload(&injected)
            .is_err());
    }
}

#[cfg(test)]
mod note_tests {
    use super::*;
    use serde_json::json;

    fn attachment() -> Value {
        json!({
            "id": "0123456789abcdef0123456789abcdef",
            "noteId": "n-1",
            "name": "Floor plan.png",
            "mimeType": "image/png",
            "size": 1024,
            "sha256": "ab".repeat(32),
            "sealedBy": "fedcba9876543210fedcba9876543210",
            "index": "bafkreigh2akiscaildc",
            "createdAt": "2026-11-09T09:00:00Z",
        })
    }

    #[test]
    fn note_attachment_size_is_bounded_below_at_and_above_the_limit() {
        for (size, ok) in [
            (MAX_NOTE_ATTACHMENT_BYTES - 1, true),
            (MAX_NOTE_ATTACHMENT_BYTES, true),
            (MAX_NOTE_ATTACHMENT_BYTES + 1, false),
        ] {
            let mut payload = attachment();
            payload["size"] = json!(size);
            assert_eq!(
                EntityType::NoteAttachment
                    .validate_payload(&payload)
                    .is_ok(),
                ok,
                "{size}"
            );
        }
    }

    #[test]
    fn note_attachment_refuses_paths_bad_hashes_and_unsealed_files() {
        assert!(EntityType::NoteAttachment
            .validate_payload(&attachment())
            .is_ok());
        let name_at_limit = "a".repeat(MAX_NOTE_ATTACHMENT_NAME_CHARS);
        let name_over = "a".repeat(MAX_NOTE_ATTACHMENT_NAME_CHARS + 1);
        for (field, value, ok) in [
            ("name", json!(name_at_limit), true),
            ("name", json!(name_over), false),
            ("name", json!("../secrets.txt"), false),
            ("name", json!("a\\b.txt"), false),
            ("name", json!("line\nbreak.txt"), false),
            ("id", json!("0123456789ABCDEF0123456789ABCDEF"), false),
            ("sha256", json!("zz".repeat(32)), false),
            ("mimeType", json!("text/html; charset=utf-8"), false),
            ("mimeType", json!("image"), false),
            ("index", json!(null), false),
            ("index", json!("bafy/../x"), false),
            ("sealedBy", json!("short"), false),
            ("size", json!(-1), false),
        ] {
            let mut payload = attachment();
            payload[field] = value.clone();
            assert_eq!(
                EntityType::NoteAttachment
                    .validate_payload(&payload)
                    .is_ok(),
                ok,
                "{field} = {value}"
            );
        }
    }

    fn task_attachment() -> Value {
        json!({
            "id": "0123456789abcdef0123456789abcdef",
            "taskId": "task-1",
            "name": "Floor plan.png",
            "mimeType": "image/png",
            "size": 1024,
            "sha256": "ab".repeat(32),
            "sealedBy": "fedcba9876543210fedcba9876543210",
            "index": "bafkreigh2akiscaildc",
            "createdAt": "2026-11-09T09:00:00Z",
        })
    }

    #[test]
    fn task_attachment_size_is_bounded_below_at_and_above_the_limit() {
        for (size, ok) in [
            (MAX_TASK_ATTACHMENT_BYTES - 1, true),
            (MAX_TASK_ATTACHMENT_BYTES, true),
            (MAX_TASK_ATTACHMENT_BYTES + 1, false),
        ] {
            let mut payload = task_attachment();
            payload["size"] = json!(size);
            assert_eq!(
                EntityType::TaskAttachment
                    .validate_payload(&payload)
                    .is_ok(),
                ok,
                "{size}"
            );
        }
    }

    #[test]
    fn task_attachment_refuses_paths_bad_hashes_and_unsealed_files() {
        assert!(EntityType::TaskAttachment
            .validate_payload(&task_attachment())
            .is_ok());
        // The mail source fields are optional, and bounded when present.
        let mut sourced = task_attachment();
        sourced["sourceMessageId"] = json!("msg-1");
        sourced["sourceAttachmentId"] = json!("att-1");
        assert!(EntityType::TaskAttachment
            .validate_payload(&sourced)
            .is_ok());
        let name_at_limit = "a".repeat(MAX_TASK_ATTACHMENT_NAME_CHARS);
        let name_over = "a".repeat(MAX_TASK_ATTACHMENT_NAME_CHARS + 1);
        for (field, value, ok) in [
            ("name", json!(name_at_limit), true),
            ("name", json!(name_over), false),
            ("name", json!("../secrets.txt"), false),
            ("name", json!("a\\b.txt"), false),
            ("name", json!("line\nbreak.txt"), false),
            ("name", json!(""), false),
            ("id", json!("0123456789ABCDEF0123456789ABCDEF"), false),
            ("id", json!("short"), false),
            ("taskId", json!(""), false),
            ("taskId", json!("a".repeat(129)), false),
            ("taskId", json!("task\n1"), false),
            ("taskId", json!(null), false),
            ("sha256", json!("zz".repeat(32)), false),
            ("sha256", json!("AB".repeat(32)), false),
            ("mimeType", json!("text/html; charset=utf-8"), false),
            ("mimeType", json!("image"), false),
            ("mimeType", json!("image/"), false),
            ("index", json!(null), false),
            ("index", json!(""), false),
            ("index", json!("bafy/../x"), false),
            ("index", json!("a".repeat(129)), false),
            ("sealedBy", json!("short"), false),
            (
                "sealedBy",
                json!("fedcba9876543210fedcba9876543210fedc"),
                false,
            ),
            ("size", json!(-1), false),
            ("size", json!("1024"), false),
            ("createdAt", json!("a".repeat(65)), false),
            ("sourceMessageId", json!("a".repeat(2_049)), false),
            ("sourceAttachmentId", json!("a".repeat(2_049)), false),
            ("sourceMessageId", json!(42), false),
        ] {
            let mut payload = task_attachment();
            payload[field] = value.clone();
            assert_eq!(
                EntityType::TaskAttachment
                    .validate_payload(&payload)
                    .is_ok(),
                ok,
                "{field} = {value}"
            );
        }
        // Missing required fields are refused.
        for field in [
            "id", "taskId", "name", "mimeType", "size", "sha256", "sealedBy", "index",
        ] {
            let mut payload = task_attachment();
            payload.as_object_mut().unwrap().remove(field);
            assert!(
                EntityType::TaskAttachment
                    .validate_payload(&payload)
                    .is_err(),
                "missing {field}"
            );
        }
        assert_eq!(EntityType::TaskAttachment.as_str(), "task_attachment");
        assert_eq!(
            "task_attachment".parse::<EntityType>(),
            Ok(EntityType::TaskAttachment)
        );
    }

    fn note(body: &str) -> Value {
        json!({"id": "n-1", "title": "Plans", "body": body, "createdAt": "2026-11-09T09:00:00Z", "trashed": false})
    }

    fn daily(date: &str, id: &str, title: &str) -> Value {
        json!({"id": id, "title": title, "body": "", "dailyDate": date})
    }

    #[test]
    fn note_star_is_optional_and_accepts_only_booleans() {
        let mut payload = note("Text");
        assert!(EntityType::Note.validate_payload(&payload).is_ok());
        for value in [json!(true), json!(false), Value::Null] {
            payload["starred"] = value;
            assert!(EntityType::Note.validate_payload(&payload).is_ok());
        }
        for value in [json!("yes"), json!(1), json!({})] {
            payload["starred"] = value;
            assert!(EntityType::Note.validate_payload(&payload).is_err());
        }
    }

    #[test]
    fn note_exclude_from_ai_is_optional_and_accepts_only_booleans() {
        let mut payload = note("Text");
        assert!(EntityType::Note.validate_payload(&payload).is_ok());
        for value in [json!(true), json!(false), Value::Null] {
            payload["excludeFromAi"] = value;
            assert!(EntityType::Note.validate_payload(&payload).is_ok());
        }
        for value in [json!("yes"), json!(1), json!({})] {
            payload["excludeFromAi"] = value;
            assert!(EntityType::Note.validate_payload(&payload).is_err());
        }
    }

    #[test]
    fn note_body_limit_counts_the_encoded_value_below_at_and_above_the_limit() {
        // The encoding adds two quote bytes; a newline encodes as two bytes.
        let at_limit = "a".repeat(MAX_NOTE_BODY_BYTES - 2);
        assert_eq!(note_body_bytes(&at_limit), MAX_NOTE_BODY_BYTES);
        assert!(EntityType::Note
            .validate_payload(&note(&at_limit[1..]))
            .is_ok());
        assert!(EntityType::Note.validate_payload(&note(&at_limit)).is_ok());
        let above = format!("{at_limit}a");
        assert!(EntityType::Note.validate_payload(&note(&above)).is_err());
        let escaped = "\n".repeat((MAX_NOTE_BODY_BYTES - 2) / 2 + 1);
        assert!(escaped.len() < MAX_NOTE_BODY_BYTES);
        assert!(EntityType::Note.validate_payload(&note(&escaped)).is_err());
    }

    #[test]
    fn note_accepts_an_empty_body_and_later_fields_but_not_a_missing_body_or_bad_title() {
        assert!(EntityType::Note.validate_payload(&note("")).is_ok());
        let mut later = note("text");
        later["tags"] = json!(["work"]);
        assert!(EntityType::Note.validate_payload(&later).is_ok());
        let mut missing = note("x");
        missing.as_object_mut().unwrap().remove("body");
        assert!(EntityType::Note.validate_payload(&missing).is_err());
        for title in ["", "  ", "Line\nbreak"] {
            let mut bad = note("x");
            bad["title"] = json!(title);
            assert!(
                EntityType::Note.validate_payload(&bad).is_err(),
                "{title:?}"
            );
        }
        let mut long = note("x");
        long["title"] = json!("t".repeat(MAX_NOTE_TITLE_CHARS + 1));
        assert!(EntityType::Note.validate_payload(&long).is_err());
        long["title"] = json!("t".repeat(MAX_NOTE_TITLE_CHARS));
        assert!(EntityType::Note.validate_payload(&long).is_ok());
        let mut trashed = note("x");
        trashed["trashed"] = json!("yes");
        assert!(EntityType::Note.validate_payload(&trashed).is_err());
    }

    #[test]
    fn daily_note_id_title_and_date_must_agree() {
        let ok = daily("2026-11-09", "daily:2026-11-09", "2026-11-09");
        assert!(EntityType::Note.validate_payload(&ok).is_ok());
        for bad in [
            daily("2026-11-09", "daily:2026-11-10", "2026-11-09"),
            daily("2026-11-09", "n-1", "2026-11-09"),
            daily("2026-11-09", "daily:2026-11-09", "Monday"),
            daily("2026/11/09", "daily:2026/11/09", "2026/11/09"),
        ] {
            assert!(EntityType::Note.validate_payload(&bad).is_err(), "{bad}");
        }
        let mut undated = note("x");
        undated["id"] = json!("daily:2026-11-09");
        assert!(EntityType::Note.validate_payload(&undated).is_err());
    }
}

#[cfg(test)]
mod offered_time_hold_tests {
    use super::*;
    use serde_json::json;

    fn valid() -> Value {
        json!({"hold": {
            "id": "send-1:1",
            "accountId": "me@example.com",
            "threadId": "thread-1",
            "recipients": [{"email": "stan@example.com", "name": "Stan"}, {"email": "ana@example.com"}],
            "start": "2099-12-03T18:00:00Z",
            "end": "2099-12-03T19:00:00Z",
            "offeredAt": "2099-11-28T12:00:00Z",
            "expiresAt": "2099-12-05T12:00:00Z"
        }})
    }

    #[test]
    fn hold_snapshots_accept_references_and_reject_content_and_unbounded_lists() {
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&valid())
            .is_ok());
        let mut released = valid();
        released["hold"]["releasedAt"] = json!("2099-11-29T12:00:00Z");
        released["hold"]["releaseReason"] = json!("booked");
        released["hold"]["conflict"] = json!({"title": "Lunch with Stan", "start": "2099-12-03T18:00:00Z", "end": "2099-12-03T19:00:00Z"});
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&released)
            .is_ok());
        // A new message has no conversation yet; its sent message stands in.
        let mut new_message = valid();
        new_message["hold"]
            .as_object_mut()
            .unwrap()
            .remove("threadId");
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&new_message)
            .is_err());
        new_message["hold"]["sentMessageId"] = json!("provider-1");
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&new_message)
            .is_ok());

        for key in ["body", "subject", "accessToken"] {
            let mut extra = valid();
            extra["hold"][key] = json!("private");
            assert!(
                EntityType::OfferedTimeHold
                    .validate_payload(&extra)
                    .is_err(),
                "{key}"
            );
        }
        let mut outside = valid();
        outside["body"] = json!("private");
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&outside)
            .is_err());
        let mut reason = valid();
        reason["hold"]["releaseReason"] = json!("deleted");
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&reason)
            .is_err());
        let mut crowd = valid();
        crowd["hold"]["recipients"] = json!(vec![
            json!({"email": "x@example.com"});
            MAX_OFFERED_TIME_HOLD_RECIPIENTS + 1
        ]);
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&crowd)
            .is_err());
        let mut at_limit = valid();
        at_limit["hold"]["recipients"] = json!(vec![
            json!({"email": "x@example.com"});
            MAX_OFFERED_TIME_HOLD_RECIPIENTS
        ]);
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&at_limit)
            .is_ok());
        let mut long_title = released.clone();
        long_title["hold"]["conflict"]["title"] =
            json!("x".repeat(MAX_OFFERED_TIME_HOLD_CONFLICT_TITLE_CHARS + 1));
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&long_title)
            .is_err());
        let mut recipient_extra = valid();
        recipient_extra["hold"]["recipients"][0]["body"] = json!("private");
        assert!(EntityType::OfferedTimeHold
            .validate_payload(&recipient_extra)
            .is_err());
    }

    #[test]
    fn draft_payloads_with_and_without_offered_times_both_validate() {
        let hash = "a".repeat(64);
        let draft = |content: &str| json!({"id": "draft-1", "contentHash": hash, format!("content:{hash}:0"): content});
        let older = r#"{"id":"draft-1","subject":"Lunch"}"#;
        let newer = r#"{"id":"draft-1","subject":"Lunch","offeredTimes":[{"start":"2099-12-03T18:00:00Z","end":"2099-12-03T19:00:00Z"}]}"#;
        assert!(EntityType::Draft.validate_payload(&draft(older)).is_ok());
        assert!(EntityType::Draft.validate_payload(&draft(newer)).is_ok());
    }
}

#[cfg(test)]
mod snippet_and_field_limit_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn snippet_payloads_enforce_char_and_json_byte_limits() {
        let name_at_limit = "n".repeat(MAX_SNIPPET_NAME_CHARS);
        let name_over = "n".repeat(MAX_SNIPPET_NAME_CHARS + 1);
        assert!(EntityType::Snippet
            .validate_payload(&json!({"name": name_at_limit, "body": "ok"}))
            .is_ok());
        assert!(EntityType::Snippet
            .validate_payload(&json!({"name": name_over, "body": "ok"}))
            .is_err());

        let ascii_at_limit = "a".repeat(MAX_SNIPPET_BODY_CHARS);
        let ascii_over = "a".repeat(MAX_SNIPPET_BODY_CHARS + 1);
        assert!(EntityType::Snippet
            .validate_payload(&json!({"name": "ok", "body": ascii_at_limit}))
            .is_ok());
        assert!(EntityType::Snippet
            .validate_payload(&json!({"name": "ok", "body": ascii_over}))
            .is_err());

        // 30,000 4-byte UTF-8 characters fit under 32,000 chars but exceed 96 KB JSON bytes.
        let emoji_over = "😀".repeat(30_000);
        assert!(emoji_over.chars().count() < MAX_SNIPPET_BODY_CHARS);
        assert!(snippet_body_bytes(&emoji_over) > MAX_SNIPPET_BODY_BYTES);
        assert_eq!(
            EntityType::Snippet
                .validate_payload(&json!({"name": "ok", "body": emoji_over}))
                .unwrap_err(),
            "The snippet body is too long to sync"
        );

        // Exact MAX_VALUE_BYTES JSON encoding (2 quote bytes + 24,575 * 4 + 2 = 98,304).
        let emoji_at_limit = format!("{}aa", "😀".repeat(24_575));
        assert_eq!(snippet_body_bytes(&emoji_at_limit), MAX_SNIPPET_BODY_BYTES);
        assert!(EntityType::Snippet
            .validate_payload(&json!({"name": "ok", "body": emoji_at_limit}))
            .is_ok());
        let emoji_one_over = format!("{emoji_at_limit}a");
        assert!(EntityType::Snippet
            .validate_payload(&json!({"name": "ok", "body": emoji_one_over}))
            .is_err());

        // Control characters expand to 6-byte \uXXXX JSON escapes.
        let escaped_over = "\x01".repeat(20_000);
        assert!(escaped_over.chars().count() < MAX_SNIPPET_BODY_CHARS);
        assert!(snippet_body_bytes(&escaped_over) > MAX_SNIPPET_BODY_BYTES);
        assert!(EntityType::Snippet
            .validate_payload(&json!({"name": "ok", "body": escaped_over}))
            .is_err());
    }

    #[test]
    fn validate_payload_enforces_envelope_per_field_limits_except_portable_signature_content() {
        let oversized_extra = "x".repeat(MAX_VALUE_BYTES);
        let task_with_oversized_field = json!({
            "title": "Follow up",
            "kind": "action",
            "dueKind": "none",
            "status": "open",
            "extra": oversized_extra,
        });
        assert!(EntityType::Task
            .validate_payload(&task_with_oversized_field)
            .is_err());

        let long_field_name = "f".repeat(MAX_FIELD_NAME_BYTES + 1);
        let task_with_long_key = json!({
            "title": "Follow up",
            "kind": "action",
            "dueKind": "none",
            "status": "open",
            (long_field_name): "ok",
        });
        assert!(EntityType::Task
            .validate_payload(&task_with_long_key)
            .is_err());

        // Portable signatures may hold unchunked html/text larger than MAX_VALUE_BYTES;
        // replication chunks them before writing to the replica.
        let large_html = format!("<p>{}</p>", "a".repeat(MAX_VALUE_BYTES + 100));
        assert!(EntityType::Signature
            .validate_payload(&json!({
                "id": "work",
                "name": "Work",
                "html": large_html,
                "text": "hello",
            }))
            .is_ok());
    }

    #[test]
    fn preferences_payload_rejects_malformed_known_fields_and_allows_unknown_keys() {
        for invalid in [
            json!({"availabilityPreferences": null}),
            json!({"aiFeatures": "bad"}),
            json!({"availabilityProfiles": []}),
            json!({"calendarColors": null}),
            json!({"writingProfiles": 42}),
            json!({"aiCustomEndpoints": {}}),
            json!({"aiCustomEndpointId": 123}),
            json!({"selectedAccountId": false}),
            json!({"markReadOnArchive": "yes"}),
            json!({"autoReadDelaySeconds": "fast"}),
        ] {
            assert!(
                EntityType::Preferences.validate_payload(&invalid).is_err(),
                "expected invalid: {invalid}"
            );
        }
        assert!(EntityType::Preferences
            .validate_payload(&json!({
                "availabilityPreferences": {"timeZone": "UTC"},
                "aiFeatures": {"summarize": true},
                "aiCustomEndpointId": null,
                "futurePreference": {"nested": true},
            }))
            .is_ok());
    }
}
