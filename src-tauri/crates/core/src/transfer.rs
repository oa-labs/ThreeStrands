use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305, XNonce,
};
use chrono::Utc;
use rand::Rng;
use serde::{Deserialize, Serialize};
use threestrands_sync_envelope::os_rng;

use crate::{
    ai::AiProvider,
    correspondence::validate_retention_days,
    db::Database,
    error_text::display,
    models::{
        is_known_account_provider, Account, AvailabilityPreferences, ContactGroup, ContactProfile,
        KeepInTouch, Snippet, SplitInbox,
    },
};

const FORMAT: &str = "threestrands-settings";
const VERSION: u32 = 5;
pub const EXTENSION: &str = "threestrands-settings";
const ARGON_MEMORY_KIB: u32 = 19_456;
const ARGON_ITERATIONS: u32 = 2;
const ARGON_PARALLELISM: u32 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const KEY_LEN: usize = 32;
// 1 GiB accommodates the JSON and encryption base64 overhead of 5,000
// contacts with maximum-sized photos and bounded profile fields.
const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_TEXT_LENGTH: usize = 2_048;
/// Mirrors `CALENDAR_COLORS` in src/calendarColors.ts; only these ids may be
/// stored, so an imported value never reaches an inline style as raw CSS.
const CALENDAR_COLOR_IDS: [&str; 16] = [
    "red", "coral", "orange", "amber", "yellow", "lime", "green", "teal", "cyan", "sky", "blue",
    "indigo", "purple", "pink", "brown", "gray",
];
/// Total colored calendars across every account in one transfer.
const MAX_CALENDAR_COLORS: usize = 2_000;
const MAX_CALENDAR_ACCOUNT_LENGTH: usize = 320;
const MAX_CALENDAR_ID_LENGTH: usize = 1_024;

/// Palette id by calendar account email, then calendar id.
pub type CalendarColors = BTreeMap<String, BTreeMap<String, String>>;

/// Mail accounts with a writing profile in one transfer.
const MAX_WRITING_PROFILES: usize = 200;
const MAX_WRITING_PROFILE_ACCOUNT_LENGTH: usize = 320;

/// What Draft Review knows about the user when they send from one account.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WritingProfile {
    #[serde(default)]
    pub about_you: String,
    #[serde(default)]
    pub review_instructions: String,
}

/// Writing profile by lowercased mail account email.
pub type WritingProfiles = BTreeMap<String, WritingProfile>;

/// The default availability profile's identity. Its hours are
/// `TransferPreferences::availability_preferences`, so builds without
/// profiles keep importing the user's default hours.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AvailabilityProfileName {
    pub id: String,
    pub name: String,
}

/// A named set of hours that shares the default profile's timezone and slot increment.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AvailabilityProfile {
    pub id: String,
    pub name: String,
    pub working_windows: Vec<crate::models::AvailabilityWindow>,
    pub default_duration_minutes: u32,
    pub drive_time_buffer_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AvailabilityProfiles {
    pub default_profile: AvailabilityProfileName,
    #[serde(default)]
    pub other_profiles: Vec<AvailabilityProfile>,
    /// Profile id by lowercased mail account email; absent means the default profile.
    #[serde(default)]
    pub account_defaults: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meeting_type_profiles: BTreeMap<String, String>,
}

impl Default for AvailabilityProfiles {
    fn default() -> Self {
        Self {
            default_profile: AvailabilityProfileName {
                id: "default".to_string(),
                name: "Default".to_string(),
            },
            other_profiles: Vec::new(),
            account_defaults: BTreeMap::new(),
            meeting_type_profiles: BTreeMap::new(),
        }
    }
}

impl AvailabilityProfiles {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiFeaturePreferences {
    pub draft_assist: bool,
    pub summarize: bool,
    #[serde(default)]
    pub action_extraction: bool,
    #[serde(default)]
    pub contact_enrichment: bool,
    // Version 1 exports originally included this flag. Keep emitting and
    // accepting it so transfers remain compatible across app updates even
    // though the webview no longer exposes the feature.
    #[serde(default)]
    pub classify: bool,
    // Added in 0.45 under format version 3; earlier exports omit both and
    // import with proactive suggestions off.
    #[serde(default)]
    pub proactive_briefs: bool,
    #[serde(default)]
    pub proactive_known_senders_only: bool,
    // Added in 0.46 under format version 3; earlier exports import with
    // thread chat off.
    #[serde(default)]
    pub thread_chat: bool,
    // Added under format version 3; earlier exports import with meeting AI off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub meeting_assistance: bool,
    // Added under format version 3; earlier exports import with commitment verification off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commitment_verification: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferAiCustomEndpoint {
    pub id: String,
    pub name: String,
    pub endpoint: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferPreferences {
    pub theme: String,
    // Added after version 2 shipped; exports produced before the accent
    // picker existed omit the field and default to the brand purple.
    #[serde(default = "default_accent")]
    pub accent: String,
    pub font_scale: i64,
    pub font_family: String,
    // Added in 0.56; older exports preserve sender sizes.
    #[serde(default)]
    pub email_minimum_font_size: i64,
    // Added in 0.163; preceding exports import at 100% zoom.
    #[serde(
        default = "default_email_zoom",
        skip_serializing_if = "is_default_email_zoom"
    )]
    pub email_zoom: i64,
    // Added in 0.165; preceding exports import with the contrast floor on.
    #[serde(
        default = "default_email_text_colors",
        skip_serializing_if = "is_default_email_text_colors"
    )]
    pub email_text_colors: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mark_read_on_archive: bool,
    // Preceding exports always marked opened conversations read. Omitted
    // while on, so earlier versions (which deny unknown fields) still import.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub mark_read_on_open: bool,
    // Reading & Triage choices added together. Each is omitted at its
    // default, so earlier versions still import exports that keep it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub mark_read_on_trash: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_total_inbox_count: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mark_read_on_snooze: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub snooze_returns_unread: bool,
    #[serde(
        default = "default_after_triage",
        skip_serializing_if = "is_default_after_triage"
    )]
    pub after_triage: String,
    pub auto_read_delay_seconds: i64,
    pub load_remote_images: bool,
    #[serde(
        default = "default_show_starred_inbox",
        skip_serializing_if = "is_default_show_starred_inbox"
    )]
    pub show_starred_inbox: bool,
    pub selected_account_id: Option<String>,
    pub ai_provider: AiProvider,
    pub ai_model: String,
    // Added in 0.53 under format version 3; earlier exports omit it and
    // import with no fast model, so every feature keeps using `ai_model`.
    #[serde(default)]
    pub ai_fast_model: String,
    pub ai_endpoint: String,
    // Added for multiple custom endpoints; omitted when empty so earlier
    // versions still import exports that do not configure custom endpoints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_custom_endpoints: Vec<TransferAiCustomEndpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_custom_endpoint_id: Option<String>,
    pub ai_features: AiFeaturePreferences,
    #[serde(default = "default_availability_preferences")]
    pub availability_preferences: AvailabilityPreferences,
    // Added in 0.73 under format version 3; earlier exports omit it and
    // import with every calendar on the default color. Omitted when empty
    // so an export without colors still imports into earlier builds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub calendar_colors: CalendarColors,
    // Added in 0.171 under format version 5; earlier exports import with no
    // writing profiles. Omitted when empty so an export without profiles
    // still imports into earlier builds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub writing_profiles: WritingProfiles,
    // Added under format version 5; earlier exports import with no custom
    // meeting summary instructions. Omitted when empty so an export without
    // instructions still imports into earlier builds.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub meeting_summary_instructions: String,
    // Added in 0.182 under format version 5; earlier exports import with only
    // the Default profile. Omitted when that is all there is, so such an
    // export still imports into earlier builds.
    #[serde(default, skip_serializing_if = "AvailabilityProfiles::is_default")]
    pub availability_profiles: AvailabilityProfiles,
}

fn default_email_zoom() -> i64 {
    100
}

fn is_default_email_zoom(value: &i64) -> bool {
    *value == default_email_zoom()
}

fn default_show_starred_inbox() -> bool {
    true
}

fn is_default_show_starred_inbox(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_after_triage() -> String {
    "older".to_string()
}

fn is_default_after_triage(value: &String) -> bool {
    *value == default_after_triage()
}

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn default_email_text_colors() -> String {
    "contrast".to_string()
}

fn is_default_email_text_colors(value: &String) -> bool {
    *value == default_email_text_colors()
}

fn default_accent() -> String {
    "purple".to_string()
}

fn default_availability_preferences() -> AvailabilityPreferences {
    AvailabilityPreferences {
        time_zone: "UTC".to_string(),
        working_windows: (1..=5)
            .map(|weekday| crate::models::AvailabilityWindow {
                weekday,
                start: "09:00".to_string(),
                end: "17:00".to_string(),
            })
            .collect(),
        default_duration_minutes: 30,
        slot_increment_minutes: 15,
        drive_time_buffer_minutes: 0,
        minimum_notice_minutes: crate::models::DEFAULT_MINIMUM_NOTICE_MINUTES,
        meeting_break_minutes: 0,
        max_meetings_per_day: 0,
    }
}

impl TransferPreferences {
    fn validate(&self) -> Result<(), String> {
        if !matches!(self.theme.as_str(), "light" | "dark" | "system") {
            return Err("The transfer contains an invalid theme".to_string());
        }
        if !matches!(
            self.accent.as_str(),
            "purple" | "blue" | "teal" | "green" | "amber" | "rose" | "graphite"
        ) {
            return Err("The transfer contains an invalid accent color".to_string());
        }
        if !(80..=140).contains(&self.font_scale) {
            return Err("The transfer contains an invalid font scale".to_string());
        }
        validate_required_text("font family", &self.font_family, 200)?;
        // Mirrors the reader preference bounds in emailRenderingPolicy.ts.
        if self.email_minimum_font_size != 0 && !(12..=32).contains(&self.email_minimum_font_size) {
            return Err("The transfer contains an invalid minimum email font size".to_string());
        }
        // Mirrors EMAIL_ZOOM in emailRenderingPolicy.ts at the native boundary.
        if !(50..=200).contains(&self.email_zoom) {
            return Err("The transfer contains an invalid email zoom".to_string());
        }
        // Mirrors EMAIL_TEXT_COLORS in emailRenderingPolicy.ts.
        if !matches!(
            self.email_text_colors.as_str(),
            "sender" | "contrast" | "app"
        ) {
            return Err("The transfer contains an invalid email text color mode".to_string());
        }
        // Mirrors AFTER_TRIAGE_CHOICES in settings.ts.
        if !matches!(self.after_triage.as_str(), "older" | "newer" | "list") {
            return Err("The transfer contains an invalid choice for after archiving".to_string());
        }
        if !(0..=60).contains(&self.auto_read_delay_seconds) {
            return Err("The transfer contains an invalid read delay".to_string());
        }
        if let Some(account_id) = &self.selected_account_id {
            validate_text("selected account", account_id, 320)?;
        }
        validate_text("AI model", &self.ai_model, MAX_TEXT_LENGTH)?;
        validate_text("AI fast model", &self.ai_fast_model, MAX_TEXT_LENGTH)?;
        validate_text("AI endpoint", &self.ai_endpoint, MAX_TEXT_LENGTH)?;
        validate_custom_endpoints(
            &self.ai_custom_endpoints,
            self.ai_custom_endpoint_id.as_deref(),
        )?;
        crate::availability::validate_preferences(&self.availability_preferences)
            .map_err(|_| "The transfer contains invalid availability preferences".to_string())?;
        validate_calendar_colors(&self.calendar_colors)?;
        validate_writing_profiles(&self.writing_profiles)?;
        if !crate::recording::policy::meeting_summary_instructions_valid(
            &self.meeting_summary_instructions,
        ) {
            return Err("The transfer contains invalid meeting summary instructions".to_string());
        }
        validate_availability_profiles(&self.availability_profiles, &self.availability_preferences)
    }
}

fn validate_custom_endpoints(
    endpoints: &[TransferAiCustomEndpoint],
    selected_id: Option<&str>,
) -> Result<(), String> {
    if endpoints.len() > 32 {
        return Err("The transfer contains too many custom AI endpoints".into());
    }
    let mut seen = std::collections::HashSet::new();
    for entry in endpoints {
        let id = entry.id.trim();
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("The transfer contains an invalid custom AI endpoint id".into());
        }
        if !seen.insert(id) {
            return Err("The transfer contains duplicate custom AI endpoint ids".into());
        }
        validate_text("custom AI endpoint name", &entry.name, 120)?;
        validate_text("custom AI endpoint URL", &entry.endpoint, MAX_TEXT_LENGTH)?;
    }
    if let Some(id) = selected_id {
        let trimmed = id.trim();
        if trimmed.is_empty()
            || trimmed.len() > 64
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("The transfer contains an invalid selected custom AI endpoint id".into());
        }
    }
    Ok(())
}

/// Earlier builds could store control characters in the local instructions.
/// Clean local text before validating the export; imported bundles stay strict.
fn sanitize_local_export_preferences(mut preferences: TransferPreferences) -> TransferPreferences {
    preferences.meeting_summary_instructions =
        crate::recording::policy::sanitize_meeting_summary_instructions(
            &preferences.meeting_summary_instructions,
        );
    preferences
}

fn validate_availability_profiles(
    profiles: &AvailabilityProfiles,
    shared: &AvailabilityPreferences,
) -> Result<(), String> {
    use crate::availability::{
        MAX_AVAILABILITY_ACCOUNT_DEFAULTS, MAX_AVAILABILITY_PROFILES,
        MAX_AVAILABILITY_PROFILE_ID_CHARS, MAX_AVAILABILITY_PROFILE_NAME_CHARS,
    };
    let invalid = || "The transfer contains an invalid availability profile".to_string();
    if profiles.other_profiles.len() >= MAX_AVAILABILITY_PROFILES
        || profiles.account_defaults.len() > MAX_AVAILABILITY_ACCOUNT_DEFAULTS
    {
        return Err(invalid());
    }
    let names = std::iter::once((&profiles.default_profile.id, &profiles.default_profile.name))
        .chain(
            profiles
                .other_profiles
                .iter()
                .map(|profile| (&profile.id, &profile.name)),
        );
    let mut ids = HashSet::new();
    let mut lowercase_names = HashSet::new();
    for (id, name) in names {
        // Names are shown as typed, so they arrive trimmed, and two profiles
        // can't share a name in any letter case.
        validate_required_text(
            "availability profile id",
            id,
            MAX_AVAILABILITY_PROFILE_ID_CHARS,
        )
        .map_err(|_| invalid())?;
        // The limit counts characters, as the name field does; a character is at most four bytes.
        validate_required_text(
            "availability profile name",
            name,
            MAX_AVAILABILITY_PROFILE_NAME_CHARS * 4,
        )
        .map_err(|_| invalid())?;
        if name.chars().count() > MAX_AVAILABILITY_PROFILE_NAME_CHARS
            || name.trim() != name
            || !ids.insert(id.as_str())
            || !lowercase_names.insert(name.to_lowercase())
        {
            return Err(invalid());
        }
    }
    for profile in &profiles.other_profiles {
        crate::availability::validate_preferences(&AvailabilityPreferences {
            time_zone: shared.time_zone.clone(),
            working_windows: profile.working_windows.clone(),
            default_duration_minutes: profile.default_duration_minutes,
            slot_increment_minutes: shared.slot_increment_minutes,
            drive_time_buffer_minutes: profile.drive_time_buffer_minutes,
            minimum_notice_minutes: shared.minimum_notice_minutes,
            meeting_break_minutes: shared.meeting_break_minutes,
            max_meetings_per_day: shared.max_meetings_per_day,
        })
        .map_err(|_| invalid())?;
    }
    for (meeting_type, id) in &profiles.meeting_type_profiles {
        if !crate::ai::find_times::MEETING_TYPES.contains(&meeting_type.as_str())
            || !ids.contains(id.as_str())
        {
            return Err(invalid());
        }
    }
    for (account, id) in &profiles.account_defaults {
        validate_required_text(
            "availability profile account",
            account,
            MAX_WRITING_PROFILE_ACCOUNT_LENGTH,
        )
        .map_err(|_| invalid())?;
        if *account != account.to_lowercase()
            || !profiles
                .other_profiles
                .iter()
                .any(|profile| profile.id == *id)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn validate_writing_profiles(profiles: &WritingProfiles) -> Result<(), String> {
    let invalid = || "The transfer contains an invalid writing profile".to_string();
    if profiles.len() > MAX_WRITING_PROFILES {
        return Err(invalid());
    }
    for (account, profile) in profiles {
        validate_required_text(
            "writing profile account",
            account,
            MAX_WRITING_PROFILE_ACCOUNT_LENGTH,
        )
        .map_err(|_| invalid())?;
        // Keys are lowercased so one account cannot carry two profiles, and a
        // profile with nothing in it is not stored.
        if *account != account.to_lowercase()
            || (profile.about_you.trim().is_empty()
                && profile.review_instructions.trim().is_empty())
        {
            return Err(invalid());
        }
        for (text, limit) in [
            (
                &profile.about_you,
                crate::ai::MAX_WRITING_PROFILE_ABOUT_CHARS,
            ),
            (
                &profile.review_instructions,
                crate::ai::MAX_WRITING_PROFILE_INSTRUCTIONS_CHARS,
            ),
        ] {
            // Multi-line text: the limit counts characters, as Draft Review
            // does, and line breaks and tabs are the only control characters.
            if text.chars().count() > limit
                || text
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t')
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn validate_calendar_colors(colors: &CalendarColors) -> Result<(), String> {
    let invalid = || "The transfer contains invalid calendar colors".to_string();
    if colors.values().map(BTreeMap::len).sum::<usize>() > MAX_CALENDAR_COLORS {
        return Err(invalid());
    }
    for (account_id, calendars) in colors {
        validate_required_text("calendar account", account_id, MAX_CALENDAR_ACCOUNT_LENGTH)
            .map_err(|_| invalid())?;
        if calendars.is_empty() {
            return Err(invalid());
        }
        for (calendar_id, color_id) in calendars {
            validate_required_text("calendar", calendar_id, MAX_CALENDAR_ID_LENGTH)
                .map_err(|_| invalid())?;
            if !CALENDAR_COLOR_IDS.contains(&color_id.as_str()) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferAccount {
    pub email: String,
    pub display_name: Option<String>,
    // Optional so exports made before account nicknames still import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    pub color: String,
    // Every account exported before this field existed authenticated
    // through Gmail, so an absent value defaults to it rather than an empty
    // string — no `migrate_legacy_fields` fixup needed, unlike
    // `TransferSplitInbox::account_id`.
    #[serde(default = "default_account_provider")]
    pub provider: String,
    pub sort_order: i64,
    // IMAP account's NON-SECRET server settings. Added under format version 5.
    // A V4 export (and every Gmail account) has no `imap` key, so this stays
    // `None` and the account imports as a Gmail-shaped row exactly as before —
    // the same optional-defaulted idiom as `provider` above. The PASSWORD is
    // never here: it lives only in the keychain as
    // `StoredCredential::ImapPassword`, so an IMAP account imported on another
    // device is marked `needs_reauth` until the password is re-entered. See
    // `docs/imap-design.md` ("Settings transfer and replicated sync").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap: Option<crate::provider::imap::ImapAccountSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imap_label_bindings: Vec<crate::db::imap::label_edits::ImapLabelBinding>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gmail_imap_converted: bool,
}

fn default_account_provider() -> String {
    "gmail".to_string()
}

impl From<Account> for TransferAccount {
    fn from(account: Account) -> Self {
        Self {
            email: account.email,
            // Keep the existing transfer format for an account with no sender name.
            display_name: account.display_name.filter(|name| !name.is_empty()),
            nickname: account.nickname,
            color: account.color,
            provider: account.provider,
            sort_order: account.sort_order,
            // An `Account` row carries no IMAP settings; `export` fills this in
            // from the `imap_account_settings` table for IMAP accounts.
            imap: None,
            imap_label_bindings: Vec::new(),
            gmail_imap_converted: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferSplitInbox {
    pub id: String,
    pub name: String,
    pub match_kind: String,
    pub match_value: String,
    pub sort_order: i64,
    pub created_at: String,
    // Split Inboxes were global when version 1 was introduced. Missing owners
    // are migrated to the first exported account, matching the database's
    // migration for locally stored rules.
    #[serde(default)]
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub label_bindings: Vec<crate::db::split_inboxes::SplitLabelBinding>,
}

impl From<SplitInbox> for TransferSplitInbox {
    fn from(split: SplitInbox) -> Self {
        Self {
            id: split.id,
            name: split.name,
            match_kind: split.match_kind,
            match_value: split.match_value,
            sort_order: split.sort_order,
            created_at: split.created_at,
            account_id: split.account_id,
            label_bindings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferSnippet {
    pub id: String,
    pub name: String,
    pub body: String,
    pub created_at: String,
}

impl From<Snippet> for TransferSnippet {
    fn from(snippet: Snippet) -> Self {
        Self {
            id: snippet.id,
            name: snippet.name,
            body: snippet.body,
            created_at: snippet.created_at,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferContact {
    pub id: String,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub photo_data: Option<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    /// Added in 0.67.0; earlier exports omit it.
    #[serde(default)]
    pub birthday: Option<String>,
    /// Added in 0.67.0; earlier exports omit it and import with reminders off.
    #[serde(default)]
    pub keep_in_touch: TransferKeepInTouch,
    /// Added after 0.67.0; earlier exports omit it and import as "same as
    /// mine". Left out of exports when unset so they stay readable by
    /// builds that predate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// Earlier exports omit it. Left out of exports when unset so they stay
    /// readable by builds that predate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
}
impl From<ContactProfile> for TransferContact {
    fn from(c: ContactProfile) -> Self {
        Self {
            time_zone: c.time_zone,
            phone: c.phone,
            id: c.id,
            display_name: c.display_name,
            role: c.role,
            company: c.company,
            location: c.location,
            bio: c.bio,
            notes: c.notes,
            links: c.links,
            photo_data: c.photo_data,
            favorite: c.favorite,
            addresses: c.addresses,
            birthday: c.birthday,
            keep_in_touch: c.keep_in_touch.into(),
        }
    }
}

/// The export's copy of [`KeepInTouch`]. Kept separate so the transfer can
/// reject unknown fields while the sync record stays forward compatible.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct TransferKeepInTouch {
    pub interval_days: Option<i64>,
    pub started_at: Option<String>,
    pub snoozed_until: Option<String>,
    pub snoozed_at: Option<String>,
    pub last_touch_at: Option<String>,
}
impl From<KeepInTouch> for TransferKeepInTouch {
    fn from(k: KeepInTouch) -> Self {
        Self {
            interval_days: k.interval_days,
            started_at: k.started_at,
            snoozed_until: k.snoozed_until,
            snoozed_at: k.snoozed_at,
            last_touch_at: k.last_touch_at,
        }
    }
}
impl From<&TransferKeepInTouch> for KeepInTouch {
    fn from(k: &TransferKeepInTouch) -> Self {
        Self {
            interval_days: k.interval_days,
            started_at: k.started_at.clone(),
            snoozed_until: k.snoozed_until.clone(),
            snoozed_at: k.snoozed_at.clone(),
            last_touch_at: k.last_touch_at.clone(),
        }
    }
}

/// A contact group in the export. Members are contact ids from the same
/// export's `contacts`. `color` and `icon` (0.216) are ids from
/// `src/contactGroupStyles.json`; omitted while unset, so an unstyled
/// group exports exactly as before and still imports into earlier builds.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferContactGroup {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub member_ids: Vec<String>,
    pub created_at: String,
}
impl From<ContactGroup> for TransferContactGroup {
    fn from(group: ContactGroup) -> Self {
        Self {
            id: group.id,
            name: group.name,
            color: group.color,
            icon: group.icon,
            member_ids: group.member_ids,
            created_at: group.created_at,
        }
    }
}

/// A muted sender. Added in 0.122.0.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferSenderRule {
    pub id: String,
    pub account_id: String,
    pub match_kind: String,
    pub match_value: String,
    pub action: String,
    pub created_at: String,
}
impl From<crate::models::SenderRule> for TransferSenderRule {
    fn from(rule: crate::models::SenderRule) -> Self {
        Self {
            id: rule.id,
            account_id: rule.account_id,
            match_kind: rule.match_kind,
            match_value: rule.match_value,
            action: rule.action,
            created_at: rule.created_at,
        }
    }
}

/// A sender Mark Spam blocked. Kept apart from `senderRules`, whose
/// entries an earlier version checks to be mutes: carried there, a block
/// would make that version refuse the whole file.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferBlockedSender {
    pub id: String,
    pub account_id: String,
    pub address: String,
    pub created_at: String,
    /// When the exporting device last saw the sender's mail, shown in
    /// Settings and used to prune blocks that went quiet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_matched_at: Option<String>,
}
impl From<crate::models::SenderRule> for TransferBlockedSender {
    fn from(rule: crate::models::SenderRule) -> Self {
        Self {
            id: rule.id,
            account_id: rule.account_id,
            address: rule.match_value,
            created_at: rule.created_at,
            last_matched_at: rule.last_matched_at,
        }
    }
}

/// A calendar account in the export: its address, provider, order, and
/// chosen calendars, never its tokens or OAuth client choice (the user
/// picks the client when reconnecting, as with mail accounts). Added under
/// format version 5. An export without calendar accounts leaves the field
/// out, so it still imports into earlier builds.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferCalendarAccount {
    pub email: String,
    #[serde(default = "default_calendar_provider")]
    pub provider: String,
    pub sort_order: i64,
    /// Selected calendar ids. Absent when the account never chose calendars
    /// on the exporting device; an import writes selections only for a new
    /// or uninitialized destination row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_ids: Option<Vec<String>>,
    /// Availability calendar ids. Absent when the account never chose any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_calendar_ids: Option<Vec<String>>,
}

fn default_calendar_provider() -> String {
    "google".to_string()
}

/// A per-sending-identity S/MIME signing preference: sign by
/// default, and the pinned signing certificate's fingerprint. This
/// is the non-secret preference only — keys and certificates never
/// leave the OS key store and are never exported. Added under
/// format version 5.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferSigningPreference {
    pub account_id: String,
    pub address: String,
    #[serde(default)]
    pub sign_by_default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate_fingerprint: Option<String>,
}

impl From<crate::db::SigningPreference> for TransferSigningPreference {
    fn from(preference: crate::db::SigningPreference) -> Self {
        Self {
            account_id: preference.account_id,
            address: preference.address,
            sign_by_default: preference.sign_by_default,
            certificate_fingerprint: preference.certificate_fingerprint,
        }
    }
}

impl From<&TransferSigningPreference> for crate::db::SigningPreference {
    fn from(preference: &TransferSigningPreference) -> Self {
        Self {
            account_id: preference.account_id.clone(),
            address: preference.address.clone(),
            sign_by_default: preference.sign_by_default,
            certificate_fingerprint: preference.certificate_fingerprint.clone(),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TransferPayload {
    version: u32,
    exported_at: String,
    preferences: TransferPreferences,
    accounts: Vec<TransferAccount>,
    split_inboxes: Vec<TransferSplitInbox>,
    #[serde(default)]
    snippets: Vec<TransferSnippet>,
    #[serde(default)]
    contacts: Vec<TransferContact>,
    retention_days: Option<i64>,
    /// Added in 0.79.0. An earlier export has none, and importing it keeps
    /// this device's groups instead of clearing them.
    #[serde(default)]
    contact_groups: Option<Vec<TransferContactGroup>>,
    /// Added in 0.122.0. An earlier export has none, and importing it keeps
    /// this device's muted senders instead of clearing them.
    #[serde(default)]
    sender_rules: Option<Vec<TransferSenderRule>>,
    /// Added with blocked senders. Earlier versions reject any field they
    /// don't know, so an export leaves it out when nothing is blocked and
    /// still imports there; one that carries blocks needs this version or
    /// later. An export without it keeps this device's blocked senders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blocked_senders: Option<Vec<TransferBlockedSender>>,
    /// Calendar accounts. Added under format version 5. Earlier exports
    /// have none, and importing one keeps this device's calendar accounts.
    /// Left out when empty so an export without them still imports into
    /// earlier builds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    calendar_accounts: Vec<TransferCalendarAccount>,
    /// Earlier exports preserve the destination signature library and defaults.
    #[serde(default)]
    signatures: Option<crate::signatures::SignatureLibrary>,
    /// Per-sending-identity signing preferences. Added under format
    /// version 5. Left out when the exporting device has none, so
    /// such an export still imports into builds before signing; an
    /// export without it keeps this device's preferences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signing_preferences: Option<Vec<TransferSigningPreference>>,
}

impl TransferPayload {
    fn migrate_legacy_fields(&mut self) {
        let fallback_account_id = self.accounts.first().map(|account| account.email.as_str());
        for split in &mut self.split_inboxes {
            if split.account_id.is_empty() {
                split.account_id = fallback_account_id.unwrap_or_default().to_string();
            }
        }
    }

    fn validate(&self) -> Result<(), String> {
        if !(1..=VERSION).contains(&self.version) {
            return Err(format!("Unsupported transfer version {}", self.version));
        }
        self.preferences.validate()?;
        if let Some(library) = &self.signatures {
            library.validate()?;
        }
        validate_retention_days(self.retention_days)
            .map_err(|_| "The transfer contains an invalid retention period".to_string())?;
        // Validate in import order so a payload with multiple errors reports
        // the same first error. Stage/apply still distinguishes absent and
        // empty optional sections.
        let account_emails = validate_accounts(&self.accounts)?;
        validate_split_inboxes(&self.split_inboxes, &account_emails)?;
        validate_snippets(&self.snippets)?;
        let contact_ids = validate_contacts(&self.contacts)?;
        let mut rule_ids = HashSet::new();
        validate_sender_rules(
            self.sender_rules.as_deref().unwrap_or_default(),
            &account_emails,
            &mut rule_ids,
        )?;
        validate_blocked_senders(
            self.blocked_senders.as_deref().unwrap_or_default(),
            &account_emails,
            &mut rule_ids,
        )?;
        validate_signing_preferences(
            self.signing_preferences.as_deref().unwrap_or_default(),
            &account_emails,
        )?;
        validate_calendar_accounts(&self.calendar_accounts)?;
        validate_contact_groups(
            self.contact_groups.as_deref().unwrap_or_default(),
            &contact_ids,
        )?;
        Ok(())
    }
}

/// Lowercased mail account emails, for the sections that reference an
/// account by email: Split Inboxes, muted senders, and blocked senders.
fn validate_accounts(accounts: &[TransferAccount]) -> Result<HashSet<String>, String> {
    let mut account_emails = HashSet::new();
    for account in accounts {
        validate_required_text("account email", &account.email, 320)?;
        if account.email.trim() != account.email
            || !account.email.contains('@')
            || !account_emails.insert(account.email.to_ascii_lowercase())
        {
            return Err("The transfer contains an invalid account email".to_string());
        }
        if let Some(name) = &account.display_name {
            validate_required_text("account display name", name, 200)?;
        }
        if let Some(nickname) = &account.nickname {
            if nickname.trim().is_empty()
                || nickname.chars().count() > 200
                || nickname.chars().any(char::is_control)
            {
                return Err("The transfer contains an invalid account nickname".to_string());
            }
        }
        if account.color.len() != 7
            || !account.color.starts_with('#')
            || !account.color[1..]
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        {
            return Err("The transfer contains an invalid account color".to_string());
        }
        if !is_known_account_provider(&account.provider) {
            return Err("The transfer contains an unrecognized account provider".to_string());
        }
        if account.gmail_imap_converted
            && (account.provider != "imap"
                || !account.imap.as_ref().is_some_and(|imap| {
                    imap.imap_host.eq_ignore_ascii_case("imap.gmail.com")
                        && imap.imap_username.eq_ignore_ascii_case(&account.email)
                }))
        {
            return Err("The transfer contains an invalid Gmail IMAP connection binding".into());
        }
        validate_imap_label_bindings(account)?;
    }
    Ok(account_emails)
}

fn validate_imap_label_bindings(account: &TransferAccount) -> Result<(), String> {
    let bindings = &account.imap_label_bindings;
    if bindings.len() > 10_000
        || (!bindings.is_empty() && (account.imap.is_none() || account.provider != "imap"))
    {
        return Err("The transfer contains invalid IMAP label bindings".into());
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for binding in bindings {
        validate_required_text("IMAP label id", &binding.label_id, MAX_TEXT_LENGTH)?;
        if !ids.insert(&binding.label_id)
            || !(binding.label_id.starts_with("lf:")
                || binding.label_id.starts_with("folder:")
                || binding.label_id.starts_with("imap-label:"))
        {
            return Err("The transfer contains an invalid IMAP label id".into());
        }
        if let Some(mailbox) = &binding.mailbox {
            validate_required_text("IMAP label path", mailbox, MAX_TEXT_LENGTH)?;
            if !names.insert(mailbox) || !binding.uidvalidity.is_some_and(|uid| uid != 0) {
                return Err("The transfer contains an invalid IMAP label binding".into());
            }
        } else if binding.uidvalidity.is_some() {
            return Err("The transfer contains an invalid retired IMAP label binding".into());
        }
    }
    Ok(())
}

fn validate_split_inboxes(
    split_inboxes: &[TransferSplitInbox],
    account_emails: &HashSet<String>,
) -> Result<(), String> {
    let mut split_ids = HashSet::new();
    for split in split_inboxes {
        validate_required_text("Split Inbox id", &split.id, 128)?;
        if !split_ids.insert(&split.id) {
            return Err("The transfer contains a duplicate Split Inbox".to_string());
        }
        validate_required_text("Split Inbox name", &split.name, 200)?;
        validate_required_text(
            "Split Inbox match value",
            &split.match_value,
            MAX_TEXT_LENGTH,
        )?;
        if !matches!(split.match_kind.as_str(), "domain" | "label" | "pattern") {
            return Err("The transfer contains an invalid Split Inbox rule".to_string());
        }
        let mut providers = HashSet::new();
        for binding in &split.label_bindings {
            if split.match_kind != "label"
                || !matches!(binding.provider.as_str(), "gmail" | "imap")
                || !providers.insert(&binding.provider)
            {
                return Err("The transfer contains an invalid Split Inbox label binding".into());
            }
            if let Some(id) = &binding.label_id {
                validate_required_text("Split Inbox local label id", id, MAX_TEXT_LENGTH)?;
            }
        }
        if !account_emails.contains(&split.account_id.to_ascii_lowercase()) {
            return Err("The transfer contains a Split Inbox for an unknown account".to_string());
        }
    }
    Ok(())
}

fn validate_snippets(snippets: &[TransferSnippet]) -> Result<(), String> {
    let mut snippet_ids = HashSet::new();
    for snippet in snippets {
        validate_required_text("Snippet id", &snippet.id, 128)?;
        if !snippet_ids.insert(&snippet.id) {
            return Err("The transfer contains a duplicate Snippet".to_string());
        }
        validate_required_text("Snippet name", &snippet.name, 200)?;
        // Unlike the other transferred text fields, a snippet body is
        // stored HTML and may legitimately contain newlines, so it isn't
        // run through `validate_text`'s single-line control-character
        // check — only its length and emptiness matter here.
        if snippet.body.len() > 20_000 {
            return Err("The transfer contains an invalid Snippet body".to_string());
        }
        if snippet.body.trim().is_empty() {
            return Err("The transfer contains an invalid Snippet body".to_string());
        }
    }
    Ok(())
}

/// Saved contact ids, for contact groups, which reference contacts by id.
fn validate_contacts(contacts: &[TransferContact]) -> Result<HashSet<&str>, String> {
    let mut contact_ids = HashSet::new();
    let mut addresses = HashSet::new();
    for contact in contacts {
        validate_required_text("contact id", &contact.id, 128)?;
        if !contact_ids.insert(contact.id.as_str())
            || contact.addresses.is_empty()
            || contact.addresses.len() > 100
        {
            return Err("The transfer contains an invalid contact".into());
        }
        for email in &contact.addresses {
            validate_required_text("contact email", email, 320)?;
            if !email.contains('@') || !addresses.insert(email.to_ascii_lowercase()) {
                return Err("The transfer contains a duplicate or invalid contact address".into());
            }
        }
        for (name, value, max) in [
            ("display name", &contact.display_name, 200),
            ("role", &contact.role, 200),
            ("company", &contact.company, 200),
            ("location", &contact.location, 200),
            ("bio", &contact.bio, 4000),
            ("notes", &contact.notes, 8000),
        ] {
            if let Some(value) = value {
                validate_required_text(name, value, max)?;
            }
        }
        if contact.links.len() > 20
            || contact.links.iter().any(|link| {
                if link.len() > 2048 {
                    return true;
                }
                match url::Url::parse(link) {
                    Ok(url) => url.scheme() != "https" || url.host_str().is_none(),
                    Err(_) => true,
                }
            })
        {
            return Err("The transfer contains an invalid contact link".into());
        }
        crate::db::contacts::normalize_birthday(contact.birthday.as_deref())
            .map_err(|_| "The transfer contains an invalid contact birthday")?;
        if let Some(phone) = &contact.phone {
            crate::db::contacts::normalize_phone(Some(phone))
                .map_err(|_| "The transfer contains an invalid contact phone number")?;
        }
        if let Some(zone) = &contact.time_zone {
            crate::db::contacts::validate_time_zone(zone)
                .map_err(|_| "The transfer contains an invalid contact timezone")?;
        }
        crate::db::contacts::validate_keep_in_touch(&KeepInTouch::from(&contact.keep_in_touch))
            .map_err(|_| "The transfer contains invalid keep-in-touch settings")?;
        if let Some(photo) = &contact.photo_data {
            use base64::{engine::general_purpose::STANDARD, Engine};
            let bytes = STANDARD
                .decode(photo)
                .map_err(|_| "The transfer contains an invalid contact photo")?;
            crate::image_format::validate_contact_photo(&bytes)?;
        }
    }
    Ok(contact_ids)
}

/// Muted senders record their ids in `rule_ids`, which blocked senders
/// then share, so one id cannot name both a mute and a block.
fn validate_sender_rules<'a>(
    rules: &'a [TransferSenderRule],
    account_emails: &HashSet<String>,
    rule_ids: &mut HashSet<&'a str>,
) -> Result<(), String> {
    if rules.len() > crate::db::sender_rules::MAX_SENDER_RULES {
        return Err("The transfer contains too many muted senders".to_string());
    }
    for rule in rules {
        validate_required_text("muted sender id", &rule.id, 128)?;
        if !rule_ids.insert(rule.id.as_str()) {
            return Err("The transfer contains a duplicate muted sender".to_string());
        }
        if !account_emails.contains(&rule.account_id.to_ascii_lowercase()) {
            return Err("The transfer contains a muted sender for an unknown account".to_string());
        }
        if rule.action != "mute"
            || crate::db::sender_rules::normalize_rule_match(&rule.match_kind, &rule.match_value)
                .is_err()
            || chrono::DateTime::parse_from_rfc3339(&rule.created_at).is_err()
        {
            return Err("The transfer contains an invalid muted sender".to_string());
        }
    }
    Ok(())
}

fn validate_blocked_senders<'a>(
    blocks: &'a [TransferBlockedSender],
    account_emails: &HashSet<String>,
    rule_ids: &mut HashSet<&'a str>,
) -> Result<(), String> {
    let mut blocks_per_account: HashMap<String, usize> = HashMap::new();
    let mut blocked_addresses = HashSet::new();
    for block in blocks {
        validate_required_text("blocked sender id", &block.id, 128)?;
        if !rule_ids.insert(block.id.as_str()) {
            return Err("The transfer contains a duplicate blocked sender".to_string());
        }
        let account = block.account_id.to_ascii_lowercase();
        if !account_emails.contains(&account) {
            return Err(
                "The transfer contains a blocked sender for an unknown account".to_string(),
            );
        }
        let count = blocks_per_account.entry(account.clone()).or_default();
        *count += 1;
        if *count > crate::db::sender_rules::MAX_BLOCKED_SENDERS {
            return Err("The transfer contains too many blocked senders".to_string());
        }
        let address = crate::db::sender_rules::normalize_rule_match("address", &block.address)
            .map_err(|_| "The transfer contains an invalid blocked sender".to_string())?;
        if !blocked_addresses.insert((account, address))
            || chrono::DateTime::parse_from_rfc3339(&block.created_at).is_err()
            || block
                .last_matched_at
                .as_deref()
                .is_some_and(|value| chrono::DateTime::parse_from_rfc3339(value).is_err())
        {
            return Err("The transfer contains an invalid blocked sender".to_string());
        }
    }
    Ok(())
}

fn validate_signing_preferences(
    preferences: &[TransferSigningPreference],
    account_emails: &HashSet<String>,
) -> Result<(), String> {
    if preferences.len() > crate::db::signing_preferences::MAX_SIGNING_PREFERENCES {
        return Err("The transfer contains too many signing preferences".to_string());
    }
    let mut seen = HashSet::new();
    for preference in preferences {
        // Reuse the database boundary's normalization (address key
        // form, lower-case fingerprint) so an imported row stores
        // exactly what the signing commands would store.
        let normalized = crate::db::signing_preferences::normalize_preference(
            &crate::db::SigningPreference::from(preference),
        )
        .map_err(|_| "The transfer contains an invalid signing preference".to_string())?;
        let account = normalized.account_id.to_ascii_lowercase();
        if !account_emails.contains(&account) {
            return Err(
                "The transfer contains a signing preference for an unknown account".to_string(),
            );
        }
        if !seen.insert((account, normalized.address)) {
            return Err("The transfer contains a duplicate signing preference".to_string());
        }
    }
    Ok(())
}

fn validate_calendar_accounts(calendar_accounts: &[TransferCalendarAccount]) -> Result<(), String> {
    let mut calendar_emails = HashSet::new();
    for account in calendar_accounts {
        validate_required_text(
            "calendar account email",
            &account.email,
            MAX_CALENDAR_ACCOUNT_LENGTH,
        )?;
        // `google` is the only calendar provider this build stores, so
        // anything else is refused like an unknown mail provider.
        if account.email.trim() != account.email
            || !account.email.contains('@')
            || !calendar_emails.insert(account.email.to_ascii_lowercase())
            || account.provider != "google"
        {
            return Err("The transfer contains an invalid calendar account".to_string());
        }
        for ids in [&account.calendar_ids, &account.availability_calendar_ids]
            .into_iter()
            .flatten()
        {
            let mut seen = HashSet::new();
            for calendar_id in ids {
                validate_required_text("calendar id", calendar_id, MAX_CALENDAR_ID_LENGTH)?;
                if !seen.insert(calendar_id) {
                    return Err("The transfer contains a duplicate calendar id".to_string());
                }
            }
        }
    }
    Ok(())
}

/// Group members must be contacts from the same export, so `contact_ids`
/// comes from [`validate_contacts`].
fn validate_contact_groups(
    groups: &[TransferContactGroup],
    contact_ids: &HashSet<&str>,
) -> Result<(), String> {
    if groups.len() > crate::db::contact_groups::MAX_CONTACT_GROUPS {
        return Err("The transfer contains too many contact groups".into());
    }
    let mut group_ids = HashSet::new();
    let mut group_names = HashSet::new();
    for group in groups {
        validate_required_text("contact group id", &group.id, 128)?;
        validate_required_text("contact group created time", &group.created_at, 64)?;
        let name = crate::db::contact_groups::validate_group_name(&group.name)
            .map_err(|_| "The transfer contains an invalid contact group name")?;
        crate::db::contact_groups::normalize_group_color(group.color.as_deref())
            .map_err(|_| "The transfer contains an invalid contact group color")?;
        crate::db::contact_groups::normalize_group_icon(group.icon.as_deref())
            .map_err(|_| "The transfer contains an invalid contact group icon")?;
        if !group_ids.insert(&group.id) || !group_names.insert(name.to_lowercase()) {
            return Err("The transfer contains a duplicate contact group".into());
        }
        let mut members = HashSet::new();
        if group.member_ids.len() > crate::db::contact_groups::MAX_GROUP_MEMBERS
            || group
                .member_ids
                .iter()
                .any(|id| !contact_ids.contains(id.as_str()) || !members.insert(id))
        {
            return Err("The transfer contains a contact group with invalid members".into());
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EncryptedEnvelope {
    format: String,
    version: u32,
    kdf: String,
    cipher: String,
    salt: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub preferences: TransferPreferences,
    pub account_count: usize,
    pub split_inbox_count: usize,
    pub snippet_count: usize,
    pub contact_count: usize,
    pub contact_group_count: usize,
    pub sender_rule_count: usize,
    pub calendar_account_count: usize,
    pub signing_preference_count: usize,
}

/// Builds the transfer payload from the database — every field the encrypted
/// settings export carries, and ONLY those fields. This is an explicit
/// allowlist (accounts with their non-secret IMAP settings, split inboxes,
/// snippets, contacts, contact groups, muted senders, retention,
/// preferences): a new local
/// table such as the run 2b-1 label-catalog cache is never read here, so it
/// cannot leak into an export. Factored out of [`export`] so a test can build
/// the payload without the file dialog.
fn build_export_payload(
    database: &Database,
    preferences: TransferPreferences,
) -> Result<TransferPayload, String> {
    let accounts = database
        .list_accounts()?
        .into_iter()
        .map(|account| {
            // IMAP accounts carry their non-secret server settings in the
            // export (format version 5); Gmail accounts have none. The
            // password is never read here — it lives only in the keychain.
            let imap = database.imap_account_settings(&account.email)?;
            let mut transfer = TransferAccount::from(account);
            if imap.is_some() {
                transfer.imap_label_bindings = database.imap_label_bindings(&transfer.email)?;
            }
            transfer.gmail_imap_converted = database.is_gmail_imap_conversion(&transfer.email)?;
            transfer.imap = imap;
            Ok::<_, String>(transfer)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let split_inboxes = database
        .list_split_inboxes()?
        .into_iter()
        .map(|split| {
            let mut transfer = TransferSplitInbox::from(split);
            transfer.label_bindings = database.split_label_bindings(&transfer.id)?;
            Ok::<_, String>(transfer)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let snippets = database
        .list_snippets()?
        .into_iter()
        .map(TransferSnippet::from)
        .collect();
    let contacts = database
        .list_saved_contact_profiles()?
        .into_iter()
        .map(TransferContact::from)
        .collect();
    let contact_groups = database
        .list_contact_groups()?
        .into_iter()
        .map(TransferContactGroup::from)
        .collect();
    let (blocked_senders, sender_rules): (Vec<_>, Vec<_>) = database
        .list_sender_rules()?
        .into_iter()
        .partition(|rule| rule.action == "block");
    let sender_rules = sender_rules
        .into_iter()
        .map(TransferSenderRule::from)
        .collect();
    let blocked_senders: Vec<TransferBlockedSender> = blocked_senders
        .into_iter()
        .map(TransferBlockedSender::from)
        .collect();
    // Calendar accounts carry their chosen calendars but never the OAuth
    // client binding or any credential: those stay on this device, and an
    // imported account waits for reconnect like a mail account does.
    let calendar_accounts = database
        .list_calendar_accounts()?
        .into_iter()
        .map(|account| {
            Ok::<_, String>(TransferCalendarAccount {
                calendar_ids: database.calendar_selection(&account.email)?,
                availability_calendar_ids: database
                    .availability_calendar_selection(&account.email)?,
                email: account.email,
                provider: account.provider,
                sort_order: account.sort_order,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(TransferPayload {
        version: VERSION,
        exported_at: Utc::now().to_rfc3339(),
        preferences,
        accounts,
        split_inboxes,
        snippets,
        contacts,
        retention_days: database.retention_days()?,
        contact_groups: Some(contact_groups),
        sender_rules: Some(sender_rules),
        blocked_senders: (!blocked_senders.is_empty()).then_some(blocked_senders),
        calendar_accounts,
        signatures: Some(database.signature_library()?),
        signing_preferences: {
            let preferences: Vec<TransferSigningPreference> = database
                .all_signing_preferences()?
                .into_iter()
                .map(TransferSigningPreference::from)
                .collect();
            (!preferences.is_empty()).then_some(preferences)
        },
    })
}

/// Builds and encrypts the export bytes without touching any dialog or
/// file, so async callers can run it on a blocking thread and present
/// the save dialog themselves.
pub fn build_export(
    database: &Database,
    preferences: TransferPreferences,
    password: &str,
) -> Result<Vec<u8>, String> {
    let preferences = sanitize_local_export_preferences(preferences);
    preferences.validate()?;
    validate_password(password)?;
    let payload = build_export_payload(database, preferences)?;
    let encoded = encrypt(&payload, password)?;
    validate_export_size(encoded.len() as u64)?;
    Ok(encoded)
}

/// Writes encoded export bytes to `path`, returning the path as shown
/// to the user.
pub fn write_export_file(path: &Path, encoded: &[u8]) -> Result<String, String> {
    fs::write(path, encoded).map_err(|error| format!("Could not write the export: {error}"))?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(desktop)]
pub fn export(
    database: &Database,
    preferences: TransferPreferences,
    password: &str,
) -> Result<Option<String>, String> {
    let encoded = build_export(database, preferences, password)?;
    let Some(path) = rfd::FileDialog::new()
        .set_title("Export ThreeStrands settings")
        .add_filter("ThreeStrands settings", &[EXTENSION])
        .set_file_name("settings.threestrands-settings")
        .save_file()
    else {
        return Ok(None);
    };
    write_export_file(&path, &encoded).map(Some)
}

fn validate_export_size(size: u64) -> Result<(), String> {
    if size > MAX_FILE_BYTES {
        Err("The settings export exceeds the maximum supported file size".to_string())
    } else {
        Ok(())
    }
}

/// A decrypted, validated import waiting for the user to choose which of its
/// accounts to set up on this device. Held in memory only, never on disk, and
/// replaced by the next preview.
#[derive(Clone, Default)]
pub struct StagedImport(std::sync::Arc<std::sync::Mutex<Option<TransferPayload>>>);

/// One account in a staged import, as the import dialog lists it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewAccount {
    pub email: String,
    pub display_name: Option<String>,
    pub nickname: Option<String>,
    pub provider: String,
    /// True when the account is already set up on this device; the import
    /// leaves its connection alone whatever the user picks.
    pub set_up_here: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub accounts: Vec<ImportPreviewAccount>,
}

/// Chooses, decrypts and validates an export, and stages it without writing
/// anything, so the user can pick which accounts to set up on this device.
#[cfg(desktop)]
pub fn preview_import(
    database: &Database,
    staged: &StagedImport,
    password: &str,
) -> Result<Option<ImportPreview>, String> {
    validate_password(password)?;
    let Some(path) = rfd::FileDialog::new()
        .set_title("Import ThreeStrands settings")
        .add_filter("ThreeStrands settings", &[EXTENSION])
        .pick_file()
    else {
        return Ok(None);
    };
    let payload = read_and_decrypt(&path, password)?;
    stage_import(database, staged, payload).map(Some)
}

/// [`preview_import`] from an already-chosen file, for async callers that
/// present the picker themselves and run this on a blocking thread.
#[cfg(desktop)]
pub fn preview_import_path(
    database: &Database,
    staged: &StagedImport,
    path: &Path,
    password: &str,
) -> Result<Option<ImportPreview>, String> {
    validate_password(password)?;
    let payload = read_and_decrypt(path, password)?;
    stage_import(database, staged, payload).map(Some)
}

fn stage_import(
    database: &Database,
    staged: &StagedImport,
    payload: TransferPayload,
) -> Result<ImportPreview, String> {
    payload.validate()?;
    let accounts = payload
        .accounts
        .iter()
        .map(|account| {
            let set_up_here = database
                .get_account(&account.email)?
                .is_some_and(|existing| existing.on_this_device && existing.status == "connected");
            Ok::<_, String>(ImportPreviewAccount {
                email: account.email.clone(),
                display_name: account.display_name.clone(),
                nickname: account.nickname.clone(),
                provider: account.provider.clone(),
                set_up_here,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    *staged.0.lock().map_err(display)? = Some(payload);
    Ok(ImportPreview { accounts })
}

/// Applies the staged import. Accounts named in `not_here` are imported as
/// available from another device instead of waiting to be reconnected here.
pub fn apply_staged_import(
    database: &Database,
    staged: &StagedImport,
    not_here: &[String],
) -> Result<ImportResult, String> {
    let payload = staged
        .0
        .lock()
        .map_err(display)?
        .take()
        .ok_or_else(|| "Choose a settings file to import first".to_string())?;
    let not_here = not_here
        .iter()
        .map(|email| email.to_ascii_lowercase())
        .collect::<HashSet<_>>();
    apply_import_choosing(database, payload, &not_here)
}

pub fn cancel_staged_import(staged: &StagedImport) -> Result<(), String> {
    staged.0.lock().map_err(display)?.take();
    Ok(())
}

#[cfg(test)]
fn apply_import(database: &Database, payload: TransferPayload) -> Result<ImportResult, String> {
    apply_import_choosing(database, payload, &HashSet::new())
}

fn apply_import_choosing(
    database: &Database,
    payload: TransferPayload,
    not_here: &HashSet<String>,
) -> Result<ImportResult, String> {
    payload.validate()?;
    let signing_preferences: Option<Vec<crate::db::SigningPreference>> =
        payload.signing_preferences.as_ref().map(|preferences| {
            preferences
                .iter()
                .map(crate::db::SigningPreference::from)
                .collect()
        });
    database.import_transfer_data(
        crate::db::TransferImportData {
            accounts: &payload.accounts,
            split_inboxes: &payload.split_inboxes,
            snippets: &payload.snippets,
            contacts: &payload.contacts,
            contact_groups: payload.contact_groups.as_deref(),
            sender_rules: payload.sender_rules.as_deref(),
            blocked_senders: payload.blocked_senders.as_deref(),
            calendar_accounts: &payload.calendar_accounts,
            retention_days: payload.retention_days,
            signatures: payload.signatures.as_ref(),
            signing_preferences: signing_preferences.as_deref(),
        },
        not_here,
    )?;
    Ok(ImportResult {
        preferences: payload.preferences,
        account_count: payload.accounts.len(),
        split_inbox_count: payload.split_inboxes.len(),
        snippet_count: payload.snippets.len(),
        contact_count: payload.contacts.len(),
        contact_group_count: payload.contact_groups.as_ref().map_or(0, Vec::len),
        sender_rule_count: payload.sender_rules.as_ref().map_or(0, Vec::len),
        calendar_account_count: payload.calendar_accounts.len(),
        signing_preference_count: payload.signing_preferences.as_ref().map_or(0, Vec::len),
    })
}

fn read_and_decrypt(path: &Path, password: &str) -> Result<TransferPayload, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("Could not read the export: {error}"))?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(
            "The selected file is too large to be a ThreeStrands settings export".to_string(),
        );
    }
    let encoded = fs::read(path).map_err(|error| format!("Could not read the export: {error}"))?;
    decrypt(&encoded, password)
}

fn encrypt(payload: &TransferPayload, password: &str) -> Result<Vec<u8>, String> {
    let plaintext = serde_json::to_vec(payload).map_err(display)?;
    let mut salt = [0_u8; SALT_LEN];
    let mut nonce = [0_u8; NONCE_LEN];
    os_rng().fill_bytes(&mut salt);
    os_rng().fill_bytes(&mut nonce);
    seal(&plaintext, password, &salt, &nonce)
}

fn seal(
    plaintext: &[u8],
    password: &str,
    salt: &[u8; SALT_LEN],
    nonce: &[u8; NONCE_LEN],
) -> Result<Vec<u8>, String> {
    let key = derive_key(password, salt)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(display)?;
    let ciphertext = cipher
        .encrypt(&XNonce::from(*nonce), plaintext)
        .map_err(|_| "Could not encrypt the settings export".to_string())?;
    serde_json::to_vec_pretty(&EncryptedEnvelope {
        format: FORMAT.to_string(),
        version: VERSION,
        kdf: "argon2id".to_string(),
        cipher: "xchacha20poly1305".to_string(),
        salt: STANDARD.encode(salt),
        nonce: STANDARD.encode(nonce),
        ciphertext: STANDARD.encode(ciphertext),
    })
    .map_err(display)
}

fn decrypt(encoded: &[u8], password: &str) -> Result<TransferPayload, String> {
    let envelope: EncryptedEnvelope = serde_json::from_slice(encoded)
        .map_err(|_| "This is not a valid ThreeStrands settings export".to_string())?;
    if envelope.format != FORMAT
        || !(1..=VERSION).contains(&envelope.version)
        || envelope.kdf != "argon2id"
        || envelope.cipher != "xchacha20poly1305"
    {
        return Err("This ThreeStrands settings export uses an unsupported format".to_string());
    }
    let salt = STANDARD
        .decode(envelope.salt)
        .map_err(|_| "The settings export is damaged".to_string())?;
    let nonce = STANDARD
        .decode(envelope.nonce)
        .map_err(|_| "The settings export is damaged".to_string())?;
    if salt.len() != SALT_LEN || nonce.len() != NONCE_LEN {
        return Err("The settings export is damaged".to_string());
    }
    let ciphertext = STANDARD
        .decode(envelope.ciphertext)
        .map_err(|_| "The settings export is damaged".to_string())?;
    let key = derive_key(password, &salt)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(display)?;
    let nonce = XNonce::try_from(nonce.as_slice())
        .map_err(|_| "The settings export is damaged".to_string())?;
    let plaintext = cipher
        .decrypt(&nonce, ciphertext.as_ref())
        .map_err(|_| "The password is incorrect or the settings export is damaged".to_string())?;
    let mut payload: TransferPayload = serde_json::from_slice(&plaintext)
        .map_err(|_| "The settings export contains invalid data".to_string())?;
    payload.migrate_legacy_fields();
    Ok(payload)
}

fn derive_key(password: &str, salt: &[u8]) -> Result<[u8; KEY_LEN], String> {
    let params = Params::new(
        ARGON_MEMORY_KIB,
        ARGON_ITERATIONS,
        ARGON_PARALLELISM,
        Some(KEY_LEN),
    )
    .map_err(display)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0_u8; KEY_LEN];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(display)?;
    Ok(key)
}

fn validate_password(password: &str) -> Result<(), String> {
    if password.chars().count() < 8 {
        return Err("Use a password with at least 8 characters".to_string());
    }
    if password.len() > 1_024 {
        return Err("The password is too long".to_string());
    }
    Ok(())
}

fn validate_text(label: &str, value: &str, max_length: usize) -> Result<(), String> {
    if value.len() > max_length || value.chars().any(char::is_control) {
        return Err(format!("The transfer contains an invalid {label}"));
    }
    Ok(())
}

fn validate_required_text(label: &str, value: &str, max_length: usize) -> Result<(), String> {
    validate_text(label, value, max_length)?;
    if value.trim().is_empty() {
        return Err(format!("The transfer contains an invalid {label}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
