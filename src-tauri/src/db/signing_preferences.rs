//! Per-sending-identity S/MIME signing preferences: whether mail sent
//! as an address is signed by default, and an optional pinned signing
//! certificate fingerprint. Only this non-secret preference is stored
//! — private keys and certificates stay in the OS key store, and
//! settings transfer carries exactly these rows. One row per
//! (account, sending address); rows are purged with their account.

use super::{Database, DatabaseError, DbResult};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

/// Most signing preferences one installation (or one settings
/// transfer) may carry. Each account has a handful of sending
/// identities, so this is far above any real count.
pub(crate) const MAX_SIGNING_PREFERENCES: usize = 2000;

/// A signing preference for one sending address on one account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningPreference {
    pub account_id: String,
    /// The sending address, normalized (trimmed, lower-cased) so
    /// lookups agree regardless of how the caller capitalized it.
    pub address: String,
    pub sign_by_default: bool,
    /// Pinned signing certificate: lower-case hex SHA-256 of the leaf
    /// DER, or `None` to auto-pick the identity expiring last.
    pub certificate_fingerprint: Option<String>,
}

/// The key form of a sending address: trimmed and lower-cased, the
/// same normalization sending identities use, so
/// `Alice@Example.com` and `alice@example.com` are one preference.
pub(crate) fn signing_address_key(address: &str) -> String {
    address.trim().to_ascii_lowercase()
}

/// Validates a certificate fingerprint from the command or transfer
/// boundary and returns its canonical lower-case form.
pub(crate) fn normalize_certificate_fingerprint(
    fingerprint: &str,
) -> Result<String, DatabaseError> {
    let cleaned = fingerprint.trim().to_ascii_lowercase();
    if cleaned.len() == 64 && cleaned.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(cleaned)
    } else {
        Err(DatabaseError::invalid(
            "The signing certificate fingerprint is invalid",
        ))
    }
}

fn validate_signing_key(
    account_id: &str,
    address: &str,
) -> Result<(String, String), DatabaseError> {
    let account = account_id.trim();
    if account.is_empty() || account.chars().count() > 320 || !account.contains('@') {
        return Err(DatabaseError::invalid("A valid account is required"));
    }
    let address = signing_address_key(address);
    if address.is_empty()
        || address.chars().count() > 320
        || !address.contains('@')
        || address
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"'))
    {
        return Err(DatabaseError::invalid(
            "A valid sending address is required",
        ));
    }
    Ok((account.to_string(), address))
}

fn preference_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SigningPreference> {
    Ok(SigningPreference {
        account_id: row.get(0)?,
        address: row.get(1)?,
        sign_by_default: row.get::<_, i64>(2)? != 0,
        certificate_fingerprint: row.get(3)?,
    })
}

const COLUMNS: &str = "account_id, address, sign_by_default, certificate_fingerprint";

impl Database {
    /// The signing preference for one sending address, or `None` when
    /// the user never chose one (signing off, no pinned certificate).
    pub fn signing_preference(
        &self,
        account_id: &str,
        address: &str,
    ) -> DbResult<Option<SigningPreference>> {
        let (account_id, address) = validate_signing_key(account_id, address)?;
        self.with_connection(|c| {
            Ok(c.query_row(
                &format!(
                    "SELECT {COLUMNS} FROM signing_preferences WHERE account_id=?1 AND address=?2"
                ),
                params![account_id, address],
                preference_from_row,
            )
            .optional()?)
        })
    }

    /// Stores (or replaces) the signing preference for one sending
    /// address and returns what was stored.
    pub fn set_signing_preference(
        &self,
        account_id: &str,
        address: &str,
        sign_by_default: bool,
        certificate_fingerprint: Option<&str>,
    ) -> DbResult<SigningPreference> {
        let preference = SigningPreference {
            account_id: account_id.to_string(),
            address: address.to_string(),
            sign_by_default,
            certificate_fingerprint: certificate_fingerprint.map(str::to_string),
        };
        let normalized = normalize_preference(&preference)?;
        self.with_connection(|c| {
            insert_signing_preference(c, &normalized)?;
            Ok(normalized)
        })
    }

    /// Clears the pinned certificate on every preference that pins
    /// `fingerprint` (used when that signing certificate is removed
    /// from the store, so sends auto-pick another identity instead of
    /// failing on a pin that can never resolve). Returns how many
    /// preferences changed.
    #[allow(
        dead_code,
        reason = "called by remove_signing_identity, compiled on Linux and in tests"
    )]
    pub fn clear_signing_certificate_pin(&self, fingerprint: &str) -> DbResult<usize> {
        let fingerprint = normalize_certificate_fingerprint(fingerprint)?;
        self.with_connection(|c| {
            Ok(c.execute(
                "UPDATE signing_preferences SET certificate_fingerprint=NULL \
                 WHERE certificate_fingerprint=?1",
                params![fingerprint],
            )?)
        })
    }

    /// Every stored signing preference, in (account, address) order.
    /// Settings transfer exports exactly this list.
    pub fn all_signing_preferences(&self) -> DbResult<Vec<SigningPreference>> {
        self.with_connection(|c| {
            let mut q = c.prepare(&format!(
                "SELECT {COLUMNS} FROM signing_preferences ORDER BY account_id, address"
            ))?;
            let rows = q.query_map([], preference_from_row)?;
            let collected: Result<Vec<_>, rusqlite::Error> = rows.collect();
            Ok(collected?)
        })
    }
}

/// Validates and normalizes one preference for storage: the address
/// key form and the lower-case fingerprint. Shared by the command
/// boundary and settings-transfer import.
pub(crate) fn normalize_preference(
    preference: &SigningPreference,
) -> Result<SigningPreference, DatabaseError> {
    let (account_id, address) = validate_signing_key(&preference.account_id, &preference.address)?;
    let certificate_fingerprint = preference
        .certificate_fingerprint
        .as_deref()
        .map(normalize_certificate_fingerprint)
        .transpose()?;
    Ok(SigningPreference {
        account_id,
        address,
        sign_by_default: preference.sign_by_default,
        certificate_fingerprint,
    })
}

pub(super) fn insert_signing_preference(
    connection: &rusqlite::Connection,
    preference: &SigningPreference,
) -> DbResult<()> {
    connection.execute(
        "INSERT INTO signing_preferences(account_id, address, sign_by_default, certificate_fingerprint)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(account_id, address) DO UPDATE SET
             sign_by_default=excluded.sign_by_default,
             certificate_fingerprint=excluded.certificate_fingerprint",
        params![
            preference.account_id,
            preference.address,
            i64::from(preference.sign_by_default),
            preference.certificate_fingerprint
        ],
    )?;
    Ok(())
}

/// Replaces every signing preference with the imported set. Used by
/// settings import inside the transfer transaction; the caller has
/// already validated the set (known accounts, no duplicates, within
/// [`MAX_SIGNING_PREFERENCES`]).
pub(super) fn replace_signing_preferences(
    connection: &rusqlite::Connection,
    preferences: &[SigningPreference],
) -> DbResult<()> {
    connection.execute("DELETE FROM signing_preferences", [])?;
    for preference in preferences {
        insert_signing_preference(connection, &normalize_preference(preference)?)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/signing_preferences.rs"]
mod tests;
