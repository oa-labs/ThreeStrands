use serde::{Deserialize, Serialize};

use super::mail::MessageAttachment;

/// A locally ranked address from correspondence, saved profiles, or selected
/// system contacts. Relationship reasons use visible sent-mail headers only;
/// the derived ranking is never replicated or exported.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactSuggestion {
    pub email: String,
    pub display_name: Option<String>,
    pub sent_count: i64,
    pub received_count: i64,
    pub last_interacted_at: String,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related_to: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupSuggestion {
    pub id: String,
    pub related_to: Vec<String>,
}

/// One group member as a compose recipient: the primary (first) address to
/// send to, and every address so checks can recognize the person.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GroupRecipient {
    pub contact_id: String,
    pub display_name: Option<String>,
    pub email: String,
    pub addresses: Vec<String>,
}

/// A group with its members resolved for compose.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupRecipients {
    pub id: String,
    pub name: String,
    /// Palette id from `src/contactGroupStyles.json`; `None` is the default tint.
    pub color: Option<String>,
    /// Icon id from `src/contactGroupStyles.json`; `None` is the default icon.
    pub icon: Option<String>,
    pub members: Vec<GroupRecipient>,
}

/// A named set of saved contacts, shared by every account. `member_ids`
/// lists only members whose contact is present on this device. `color` and
/// `icon` are ids from `src/contactGroupStyles.json`; `None` (serialized as
/// null) is the default look.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroup {
    pub id: String,
    pub name: String,
    pub member_ids: Vec<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactProfile {
    pub id: String,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub photo_data: Option<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    pub sent_count: i64,
    pub received_count: i64,
    pub last_interacted_at: Option<String>,
    /// `MM-DD`, or `YYYY-MM-DD` when the year is known.
    #[serde(default)]
    pub birthday: Option<String>,
    #[serde(default)]
    pub keep_in_touch: KeepInTouch,
    /// When the next keep-in-touch reminder falls due. Derived from
    /// `keep_in_touch` and mail history on every read; never stored.
    #[serde(default)]
    pub keep_in_touch_due_at: Option<String>,
    /// IANA zone this person's proposed times are assumed to be in. `None`
    /// means the same zone as the user.
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// Keep-in-touch reminder settings stored on a saved contact. Every field is
/// optional so profiles, sync records, and exports from older builds read as
/// "reminders off".
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeepInTouch {
    /// Days between touches; `None` turns reminders off.
    pub interval_days: Option<i64>,
    /// When reminders were turned on; the due date counts from here until
    /// there is any interaction.
    pub started_at: Option<String>,
    /// The next reminder is pushed to this instant until a newer touch.
    pub snoozed_until: Option<String>,
    pub snoozed_at: Option<String>,
    /// Latest touch logged by hand (a call, a coffee). It also outlives
    /// mail retention pruning.
    pub last_touch_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactRecord {
    pub id: String,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub photo_data: Option<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub birthday: Option<String>,
    #[serde(default)]
    pub keep_in_touch: KeepInTouch,
    /// Added after 0.67.0; records from older builds omit it.
    #[serde(default)]
    pub time_zone: Option<String>,
}
impl From<&ContactProfile> for ContactRecord {
    fn from(c: &ContactProfile) -> Self {
        Self {
            time_zone: c.time_zone.clone(),
            birthday: c.birthday.clone(),
            keep_in_touch: c.keep_in_touch.clone(),
            id: c.id.clone(),
            display_name: c.display_name.clone(),
            role: c.role.clone(),
            company: c.company.clone(),
            phone: c.phone.clone(),
            location: c.location.clone(),
            bio: c.bio.clone(),
            notes: c.notes.clone(),
            links: c.links.clone(),
            photo_data: c.photo_data.clone(),
            favorite: c.favorite,
            addresses: c.addresses.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactTimelineItem {
    pub thread_id: String,
    pub account_id: String,
    pub contact_email: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: String,
    pub labels: Vec<String>,
}

/// A muted or blocked sender in one account. For `action` `mute`, sync marks
/// their new mail read and archives it; for `block` (made by Mark Spam), sync
/// moves it to Spam. `match_kind` is `address` (the exact address) or
/// `domain` (anyone at it); a block is always an address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderRule {
    pub id: String,
    pub account_id: String,
    pub match_kind: String,
    pub match_value: String,
    pub action: String,
    pub created_at: String,
    /// When this device last saw new mail the rule matched (the message's
    /// date, in UTC). Device-local bookkeeping: it is left out of the
    /// synchronized record (see [`SenderRule::sync_payload`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_matched_at: Option<String>,
}

impl SenderRule {
    /// The record other devices receive. `lastMatchedAt` stays on this
    /// device: it would change with every message a blocked sender sends,
    /// and each device sees the same mail for itself.
    pub fn sync_payload(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let Some(object) = value.as_object_mut() {
            object.remove("lastMatchedAt");
        }
        value
    }
}

/// What a batch of conversation changes did to blocked senders.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMutationsResult {
    /// Blocks Mark Spam added (not ones it refreshed), for Undo to remove.
    pub created_block_ids: Vec<String>,
    /// Whether any block was added, refreshed, or removed.
    pub blocks_changed: bool,
    /// The blocks Not spam removed, in full: the app names their addresses
    /// and hands them back to Undo to restore them exactly.
    pub removed_blocks: Vec<SenderRule>,
}

/// A new mute, and what it did to conversations already in the Inbox, so the
/// app can offer Undo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MuteResult {
    pub rule: SenderRule,
    /// Conversations archived (and marked read) along with the mute.
    pub archived_thread_ids: Vec<String>,
    /// Those of them that were unread before.
    pub unread_thread_ids: Vec<String>,
}

/// Everything stored from one sender address in one account, including the
/// automated mail the contact index leaves out.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderHistory {
    pub received_count: i64,
    /// Received messages no longer marked unread.
    pub read_count: i64,
    pub first_at: Option<String>,
    /// The user's latest message to the address, from this account.
    pub last_sent_at: Option<String>,
    /// Newest first, one entry per received message.
    pub recent_received_at: Vec<String>,
    /// Conversations from the sender still in the Inbox, newest first.
    pub inbox_thread_ids: Vec<String>,
    /// Conversations from the sender outside Trash, newest first.
    pub threads: Vec<SenderThread>,
}

/// How well the user knows a message's sender, for the Trust section. Read
/// only from the local mail cache and contacts; nothing leaves the device.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderFamiliarity {
    /// Messages the user sent to the address, from any account.
    pub sent_count: i64,
    pub first_sent_at: Option<String>,
    /// Whether mail from the address arrived before this message.
    pub received_before: bool,
    /// When the earliest earlier message from the address was sent.
    pub first_received_at: Option<String>,
    /// The saved contact's name, when the address belongs to a saved contact.
    pub contact_name: Option<String>,
    /// Other addresses the user knows under the same display name: saved
    /// contacts' addresses and addresses the user has written to.
    pub name_matches: Vec<String>,
    /// Domains of saved contacts' addresses and of addresses the user has
    /// written to, lowercased.
    pub known_domains: Vec<String>,
    pub delivery_patterns: Vec<SenderDeliveryPattern>,
}

/// User-confirmed delivery relationships, scoped to one account and replicated;
/// these are evidence about a pattern, never an exemption from security checks.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderDeliveryPattern {
    pub id: String,
    pub sender_email: String,
    pub reply_to: Option<String>,
    pub link_origins: Vec<String>,
    pub authenticated: bool,
    pub source_message_id: String,
    pub confirmed_at: String,
}

/// One conversation in a sender's history, dated by the sender's newest message in it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderThread {
    pub thread_id: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: String,
}

/// Local correspondence history with one person, across every address they
/// use. Automated mail is excluded, matching the rest of the contact index.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactActivity {
    pub sent_count: i64,
    pub received_count: i64,
    pub thread_count: i64,
    pub first_at: Option<String>,
    pub last_sent_at: Option<String>,
    /// Newest first, one entry per received message.
    pub recent_received_at: Vec<String>,
}

/// One attachment a person sent, with the message it arrived on.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactFile {
    pub message_id: String,
    pub thread_id: String,
    pub subject: String,
    pub sent_at: String,
    pub attachment: MessageAttachment,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactFiles {
    /// Newest first.
    pub files: Vec<ContactFile>,
    pub total: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveContactRequest {
    pub id: Option<String>,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub photo_data: Option<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub birthday: Option<String>,
    /// `None` keeps the stored settings. The webview changes reminders only
    /// through the dedicated keep-in-touch commands, so a profile form
    /// holding an older copy can never overwrite a newer snooze or touch.
    #[serde(skip)]
    pub keep_in_touch: Option<KeepInTouch>,
    /// `None` keeps the stored zone; `Some(None)` clears it. Never read from
    /// the webview, so a profile form holding an older copy cannot overwrite it.
    #[serde(skip)]
    pub time_zone: Option<Option<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactFieldSuggestion {
    pub field: String,
    pub value: String,
    pub source_message_id: String,
    pub source_thread_id: String,
    pub excerpt: String,
}
