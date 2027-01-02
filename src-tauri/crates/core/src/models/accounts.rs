use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub configured: bool,
    /// The primary mail account's Google credentials are usable. Calendar
    /// accounts don't count; see `calendar_connected`.
    pub connected: bool,
    /// At least one calendar account is signed in.
    pub calendar_connected: bool,
    pub gmail_configured: bool,
    pub calendar_configured: bool,
    pub bundled_calendar: bool,
    pub env_override: bool,
    /// A Microsoft Entra OAuth client (bundled/env or imported) is configured,
    /// so an Outlook.com / Microsoft 365 mail or calendar account can sign
    /// in (`has_microsoft_oauth()`).
    pub microsoft_oauth_configured: bool,
    /// The built-in default Microsoft Entra client is present (compile-time
    /// or `THREESTRANDS_MICROSOFT_CLIENT_ID` env).
    pub bundled_microsoft: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub email: String,
    pub display_name: Option<String>,
    /// App-only account label; never used as the outgoing sender name.
    #[serde(default)]
    pub nickname: Option<String>,
    pub color: String,
    pub status: String,
    /// Which backend this account authenticates and syncs through, e.g.
    /// `"gmail"`. A plain string, like `status`, rather than a Rust enum: the
    /// set of valid values is enforced in `db::accounts` and mirrored by the
    /// frontend's `MailProvider` type, and a string round-trips through the
    /// database and the settings-transfer format without a mapping layer.
    pub provider: String,
    /// How this account models user-visible labels, so the UI can hide label
    /// actions a provider can never perform (rename on IMAP; create/delete/
    /// toggle on an IMAP account with no label storage) rather than offering
    /// an action that can only fail and roll back. Derived on read from the
    /// account's provider and, for IMAP, its saved `label_storage` — it is
    /// NOT a stored column. `#[serde(default)]` so an account deserialized
    /// without it (the sync projection, a settings import, an older cache
    /// row) is treated as the Gmail many-to-many model, the pre-IMAP
    /// behaviour. The settings-transfer format uses `TransferAccount`, not
    /// this struct, so this field does not reach the export.
    #[serde(default)]
    pub label_model: crate::provider::LabelModel,
    pub sort_order: i64,
    pub connected_at: String,
    pub last_synced_at: Option<String>,
    /// Whether the user set this account up on THIS device. Device-local: it
    /// is never in a replicated-sync payload or the settings export. An
    /// account another device synchronized in arrives `false` ("available,
    /// not set up here") and becomes `true` only when it connects here.
    #[serde(default = "default_on_this_device")]
    pub on_this_device: bool,
    /// Device-local OAuth client binding (`google_oauth_clients.client_id`),
    /// never exported or replicated.
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    /// Derived display name for `oauth_client_id`, populated on read.
    #[serde(default)]
    pub oauth_client_name: Option<String>,
    /// True when the account's Gmail OAuth client is unavailable on this device.
    #[serde(default)]
    pub oauth_client_missing: bool,
    /// How an IMAP account authenticates, populated on read from its saved
    /// `imap_account_settings.auth_method`; `None` for Gmail accounts (and
    /// IMAP accounts not yet set up here). Derived, like `label_model`: NOT
    /// a stored column and NOT a settings-transfer field (the transfer
    /// format carries `auth_method` inside the IMAP settings themselves).
    #[serde(default)]
    pub imap_auth_method: Option<crate::provider::imap::ImapAuthMethod>,
}

fn default_on_this_device() -> bool {
    true
}

/// The mail providers this build can connect, i.e. the `accounts.provider`
/// values it understands. [`Account::provider`] stays a plain string at the
/// storage and transfer boundary; code that has to act on the provider —
/// choosing a credential flow or a sync backend — parses it into this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailProviderKind {
    Gmail,
    /// An IMAP/SMTP account (password auth in v1). Added in Phase 1 slice 2;
    /// the IMAP sync/send implementation lands in later phases. Having the
    /// kind now lets a non-OAuth account be recorded, parsed and transferred.
    Imap,
}

impl MailProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gmail => "gmail",
            Self::Imap => "imap",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "gmail" => Some(Self::Gmail),
            "imap" => Some(Self::Imap),
            _ => None,
        }
    }
}

/// The `accounts.provider` values this build understands. Checked wherever a
/// provider string reaches storage from outside the process — today that is
/// only the settings-transfer import path, since every other writer sets it
/// from a [`MailProviderKind`] itself.
pub fn is_known_account_provider(value: &str) -> bool {
    MailProviderKind::parse(value).is_some()
}

#[cfg(test)]
mod mail_provider_kind_tests {
    use super::{is_known_account_provider, MailProviderKind};

    #[test]
    // One entry per provider; the list grows as providers are added.
    fn stored_provider_strings_round_trip() {
        for kind in [MailProviderKind::Gmail, MailProviderKind::Imap] {
            assert_eq!(MailProviderKind::parse(kind.as_str()), Some(kind));
            assert!(is_known_account_provider(kind.as_str()));
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind.as_str()),
                "the IPC spelling must match the stored one"
            );
        }
        assert_eq!(
            MailProviderKind::parse("gmail"),
            Some(MailProviderKind::Gmail)
        );
        assert_eq!(
            MailProviderKind::parse("imap"),
            Some(MailProviderKind::Imap)
        );
        assert_eq!(MailProviderKind::parse("Gmail"), None);
        assert_eq!(MailProviderKind::parse("exchange"), None);
    }
}
