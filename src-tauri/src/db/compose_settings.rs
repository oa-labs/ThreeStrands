//! Compose settings: the most recently chosen sending account, how long
//! locally cached mail is kept, and which sender signatures are checked
//! automatically.

use super::{Database, DatabaseError, DbResult};
use crate::correspondence::validate_retention_days;
use rusqlite::{params, OptionalExtension};

/// When sender signatures (DKIM/DMARC) are checked automatically, from
/// Settings → Privacy → Verify Sender Signatures. Stored on this device
/// only: settings export and replicated sync never carry it. An
/// unknown or invalid stored value reads as [`Self::Known`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignatureVerification {
    /// Automatically, only for people the user knows (mail sent to them
    /// or a saved contact) and signatures aligned with their domain.
    Known,
    /// Automatically, for everyone (the original behavior).
    All,
    /// Never automatically; only when the user asks (the Trust
    /// section's check button or one-click unsubscribe).
    Manual,
}

impl SignatureVerification {
    /// The stored spelling (`compose_settings.value`).
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Known => "known",
            Self::All => "all",
            Self::Manual => "manual",
        }
    }

    /// The stored spelling, with any unknown value read as the
    /// default, [`Self::Known`].
    pub(crate) fn from_stored(value: Option<&str>) -> Self {
        match value {
            Some("all") => Self::All,
            Some("manual") => Self::Manual,
            _ => Self::Known,
        }
    }

    /// Parses a value offered by a caller, refusing anything outside
    /// the three choices.
    pub(crate) fn parse(value: &str) -> DbResult<Self> {
        match value {
            "known" => Ok(Self::Known),
            "all" => Ok(Self::All),
            "manual" => Ok(Self::Manual),
            _ => Err(DatabaseError::Validation(format!(
                "unknown signature verification setting: {value}"
            ))),
        }
    }
}

impl Database {
    pub fn compose_identity(&self) -> DbResult<String> {
        self.with_connection(|c| {
            c.query_row(
                "SELECT value FROM compose_settings WHERE key='identity'",
                [],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| {
                DatabaseError::invalid("Connect Gmail once to establish your sender identity")
            })
        })
    }
    pub fn set_compose_identity(&self, identity: &str) -> DbResult<()> {
        self.with_connection(|c| {
            c.execute("INSERT INTO compose_settings VALUES ('identity',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [identity])?;
            Ok(())
        })
    }
    /// Establishes an initial sending identity without replacing the account
    /// the user most recently chose in an existing installation.
    pub fn ensure_compose_identity(&self, identity: &str) -> DbResult<()> {
        self.with_connection(|c| {
            c.execute(
                "INSERT INTO compose_settings(key, value) VALUES ('identity', ?1)
                 ON CONFLICT(key) DO NOTHING",
                [identity],
            )?;
            Ok(())
        })
    }
    /// How long locally cached mail is kept before `prune_expired_threads`
    /// removes it. New installations default to 90 days; existing unset
    /// settings and an explicit Forever choice remain unlimited (`None`).
    pub fn retention_days(&self) -> DbResult<Option<i64>> {
        self.read_retention_days(true)
    }

    /// Only chosen values belong in sync reconciliation, not a new device's
    /// untouched installation default. Explicit Forever writes are recorded
    /// by the command, as before.
    pub(crate) fn chosen_retention_days(&self) -> DbResult<Option<i64>> {
        self.read_retention_days(false)
    }

    fn read_retention_days(&self, include_default: bool) -> DbResult<Option<i64>> {
        self.connection()?
            .query_row(
                "SELECT value FROM compose_settings
                 WHERE key='retention_days' OR (?1 AND key='retention_days_default')
                 ORDER BY CASE key WHEN 'retention_days' THEN 0 ELSE 1 END LIMIT 1",
                [include_default],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .map(|value| {
                value
                    .parse::<i64>()
                    .map_err(|e| DatabaseError::corrupt(e.to_string()))
            })
            .transpose()
    }
    pub fn set_retention_days(&self, days: Option<i64>) -> DbResult<()> {
        validate_retention_days(days).map_err(DatabaseError::Validation)?;
        self.with_transaction(|transaction| write_retention_days(transaction, days))
    }

    /// When sender signatures are checked automatically on this
    /// device. New installations and unknown stored values read as
    /// [`SignatureVerification::Known`].
    pub fn signature_verification(&self) -> DbResult<SignatureVerification> {
        self.with_connection(|connection| {
            let value: Option<String> = connection
                .query_row(
                    "SELECT value FROM compose_settings WHERE key='signature_verification'",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(SignatureVerification::from_stored(value.as_deref()))
        })
    }

    /// Stores the Verify Sender Signatures choice on this device
    /// only. Callers must not record it for replicated sync or
    /// settings export.
    pub fn set_signature_verification(&self, setting: SignatureVerification) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO compose_settings VALUES ('signature_verification',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [setting.as_str()],
            )?;
            Ok(())
        })
    }

    /// Custom downloads folder chosen on this device, or `None` to use the
    /// operating system's default Downloads folder.
    pub fn download_directory(&self) -> DbResult<Option<String>> {
        self.with_connection(|c| {
            let value: Option<String> = c
                .query_row(
                    "SELECT value FROM compose_settings WHERE key='download_directory'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(value.filter(|path| !path.trim().is_empty()))
        })
    }

    pub fn set_download_directory(&self, path: Option<&str>) -> DbResult<()> {
        let cleaned = path.map(str::trim).filter(|value| !value.is_empty());
        self.with_connection(|c| {
            match cleaned {
                Some(value) => c.execute(
                    "INSERT INTO compose_settings VALUES ('download_directory', ?1)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    [value],
                ),
                None => c.execute(
                    "DELETE FROM compose_settings WHERE key='download_directory'",
                    [],
                ),
            }?;
            Ok(())
        })
    }

    /// Whether saving an attachment opens a Save dialog (`true`, the default)
    /// or writes directly into the configured downloads folder (`false`).
    pub fn download_prompt_each_time(&self) -> DbResult<bool> {
        self.with_connection(|c| {
            let value: Option<String> = c
                .query_row(
                    "SELECT value FROM compose_settings WHERE key='download_prompt_each_time'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(!matches!(value.as_deref(), Some("false" | "0")))
        })
    }

    pub fn set_download_prompt_each_time(&self, prompt: bool) -> DbResult<()> {
        let value = if prompt { "true" } else { "false" };
        self.with_connection(|c| {
            c.execute(
                "INSERT INTO compose_settings VALUES ('download_prompt_each_time', ?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [value],
            )?;
            Ok(())
        })
    }
}

/// Stores the retention choice, `None` for Forever, and drops the new
/// installation default so it cannot reappear underneath the choice. Used
/// by Settings and by settings import, which does not validate first.
pub(super) fn write_retention_days(
    connection: &rusqlite::Connection,
    days: Option<i64>,
) -> DbResult<()> {
    connection.execute(
        "DELETE FROM compose_settings WHERE key='retention_days_default'",
        [],
    )?;
    match days {
        Some(days) => connection.execute(
            "INSERT INTO compose_settings VALUES ('retention_days',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![days.to_string()],
        ),
        None => connection.execute("DELETE FROM compose_settings WHERE key='retention_days'", []),
    }?;
    Ok(())
}
