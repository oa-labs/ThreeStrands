//! Thin Tauri adapter around [`threestrands_core::mail_verification`].

pub use threestrands_core::mail_verification::*;

use threestrands_core::db::{StoredSmimeVerification, StoredVerification};

use crate::AppState;

/// Best-effort automatic verification for the Trust section read.
pub(crate) async fn ensure_for_message(
    state: &AppState,
    message_id: &str,
) -> (Option<StoredVerification>, Option<StoredSmimeVerification>) {
    threestrands_core::mail_verification::ensure_for_message(
        &state.database,
        &state.accounts,
        &state.mail_verification,
        message_id,
    )
    .await
}

/// Best-effort explicit verification for the Trust section's check
/// button and one-click unsubscribe.
pub(crate) async fn ensure_for_message_explicit(
    state: &AppState,
    message_id: &str,
) -> (Option<StoredVerification>, Option<StoredSmimeVerification>) {
    threestrands_core::mail_verification::ensure_for_message_explicit(
        &state.database,
        &state.accounts,
        &state.mail_verification,
        message_id,
    )
    .await
}
