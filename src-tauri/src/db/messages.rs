//! Message payload storage, attachments, and unsubscribe attempts.
//! Storage helpers reuse the caller's connection without locking or committing.

use super::{serialization_error, Database, DatabaseError, DbResult};
use crate::mime::{RawMessage, UnsubscribeMetadata};
use crate::models::{UnsubscribeMethod, UnsubscribeTarget};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

impl Database {
    pub fn attachment_message(&self, message_id: &str) -> DbResult<(String, RawMessage)> {
        let (account_id, legacy_payload, payload_z): (String, String, Option<Vec<u8>>) = self
            .with_read_connection(|connection| {
                connection
                    .query_row(
                        "SELECT t.account_id, mm.payload, mm.payload_z
                         FROM messages m
                         JOIN threads t ON t.id = m.thread_id
                         JOIN message_metadata mm ON mm.id = m.id
                         WHERE m.id = ?1",
                        [message_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?
                    .ok_or(DatabaseError::NotFound("Attachment source"))
            })?;
        // Return the reader connection before decompressing and parsing the payload.
        let payload = resolve_body(1, legacy_payload, payload_z)?;
        let message: RawMessage = serde_json::from_str(&payload).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                payload.len(),
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
        Ok((account_id, message))
    }

    /// Resolves the unsubscribe URL from locally cached message metadata and
    /// records the attempt before any external side effect occurs. The
    /// webview supplies only the stable message ID, never an arbitrary URL.
    pub fn begin_unsubscribe(&self, message_id: &str) -> DbResult<UnsubscribeTarget> {
        self.with_transaction(|transaction| {
            let (thread_id, metadata_json, legacy_html, html_z): (
                String,
                Option<String>,
                String,
                Option<Vec<u8>>,
            ) = transaction
                .query_row(
                    "SELECT thread_id, unsubscribe_json, body_html, body_html_z
                     FROM messages WHERE id = ?1",
                    [message_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?
                .ok_or(DatabaseError::NotFound("Message"))?;
            // A verified one-click endpoint outranks every header option:
            // its DKIM coverage was proven when the verdict was stored.
            let verified_one_click: Option<String> = transaction
                .query_row(
                    "SELECT one_click_url FROM message_verification WHERE message_id = ?1",
                    [message_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .filter(|url| !url.is_empty());
            if let Some(url) = verified_one_click {
                let request_id = Uuid::new_v4().to_string();
                transaction.execute(
                    "INSERT INTO unsubscribe_requests(
                            id, message_id, thread_id, method, state, created_at
                         ) VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
                    params![
                        request_id,
                        message_id,
                        thread_id,
                        unsubscribe_method_name(&UnsubscribeMethod::OneClick),
                        Utc::now().to_rfc3339(),
                    ],
                )?;
                return Ok(UnsubscribeTarget {
                    request_id,
                    method: UnsubscribeMethod::OneClick,
                    url,
                });
            }
            let mut parse_error = None;
            let cached = metadata_json.as_deref().and_then(|value| {
                serde_json::from_str::<UnsubscribeMetadata>(value)
                    .map_err(|error| {
                        parse_error = Some(serialization_error(error));
                    })
                    .ok()
            });
            // The reader builds its confirmation from the same refreshed
            // value, so the dialog names what this opens.
            let metadata = current_unsubscribe(transaction, message_id, cached)?;
            let usable = metadata.as_ref().is_some_and(|value| {
                value.mailto_url.is_some() || value.manual_web_url().is_some()
            });
            // No usable header option (including mail cached before body
            // links were stored): scan the body now. The result is not
            // written back to unsubscribe_json.
            let metadata = if usable {
                metadata
            } else {
                let body_html = resolve_body(2, legacy_html, html_z)?;
                crate::body_unsubscribe::body_unsubscribe_url(&body_html).map(|url| {
                    UnsubscribeMetadata {
                        mailto_url: None,
                        web_url: None,
                        body_url: Some(url),
                        list_id: metadata.as_ref().and_then(|value| value.list_id.clone()),
                    }
                })
            };
            let metadata = match metadata {
                Some(value) => value,
                None => {
                    return Err(match parse_error {
                        Some(error) => error,
                        None if metadata_json.is_some() => {
                            DatabaseError::invalid("This message has no usable unsubscribe option")
                        }
                        None => DatabaseError::invalid("This message has no unsubscribe option"),
                    });
                }
            };
            let (method, url) = if let Some(url) = metadata.mailto_url.as_deref() {
                (UnsubscribeMethod::Mailto, url.to_string())
            } else if let Some(url) = metadata.manual_web_url() {
                (UnsubscribeMethod::Web, url.to_string())
            } else {
                return Err(DatabaseError::invalid(
                    "This message has no usable unsubscribe option",
                ));
            };
            let request_id = Uuid::new_v4().to_string();
            transaction.execute(
                "INSERT INTO unsubscribe_requests(
                        id, message_id, thread_id, method, state, created_at
                     ) VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
                params![
                    request_id,
                    message_id,
                    thread_id,
                    unsubscribe_method_name(&method),
                    Utc::now().to_rfc3339(),
                ],
            )?;
            Ok(UnsubscribeTarget {
                request_id,
                method,
                url,
            })
        })
    }

    pub fn finish_unsubscribe(
        &self,
        request_id: &str,
        state: &str,
        http_status: Option<u16>,
        error: Option<&str>,
    ) -> DbResult<()> {
        if !matches!(state, "succeeded" | "opened" | "failed") {
            return Err(DatabaseError::invalid("Invalid unsubscribe request state"));
        }
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE unsubscribe_requests
                 SET state = ?1, http_status = ?2, completed_at = ?3, last_error = ?4
                 WHERE id = ?5 AND state = 'pending'",
                params![
                    state,
                    http_status,
                    Utc::now().to_rfc3339(),
                    error,
                    request_id
                ],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::invalid(
                "Unsubscribe request was not pending",
            ));
        }
        Ok(())
    }

    pub fn message_ids_for_thread(&self, thread_id: &str) -> DbResult<Vec<String>> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare("SELECT id FROM messages WHERE thread_id = ?1 ORDER BY sent_at")?;
            let ids = statement
                .query_map([thread_id], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(ids)
        })
    }

    /// The raw provider payload cached for `id`, if any.
    pub(crate) fn message_metadata(&self, id: &str) -> DbResult<Option<String>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT payload, payload_z FROM message_metadata WHERE id = ?1",
                    [id],
                    |row| resolve_body(0, row.get(0)?, row.get(1)?),
                )
                .optional()?)
        })
    }

    /// Whether a provider payload is cached for `id`, without decoding it.
    pub(crate) fn has_message_metadata(&self, id: &str) -> DbResult<bool> {
        self.with_connection(|connection| {
            Ok(connection.query_row(
                "SELECT count(*) FROM message_metadata WHERE id=?1",
                [id],
                |row| row.get::<_, i64>(0),
            )? > 0)
        })
    }

    pub(crate) fn put_message_metadata(&self, id: &str, payload: &str) -> DbResult<()> {
        self.with_connection(|connection| store_message_metadata(connection, id, payload))
    }
}

/// The unsubscribe metadata to show and act on for a message. An older build
/// cached a one-click POST endpoint as the header web page, so when the cache
/// names a header web page, the header options are re-derived from the cached
/// raw message. Without a readable raw message the cached value stands. The
/// result is not written back to `unsubscribe_json`.
pub(super) fn current_unsubscribe(
    connection: &Connection,
    message_id: &str,
    cached: Option<UnsubscribeMetadata>,
) -> rusqlite::Result<Option<UnsubscribeMetadata>> {
    if cached.as_ref().is_none_or(|value| value.web_url.is_none()) {
        return Ok(cached);
    }
    let raw = connection
        .query_row(
            "SELECT payload, payload_z FROM message_metadata WHERE id = ?1",
            [message_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<Vec<u8>>>(1)?)),
        )
        .optional()?;
    let refreshed = raw
        .and_then(|(legacy, compressed)| resolve_body(0, legacy, compressed).ok())
        .and_then(|payload| serde_json::from_str::<RawMessage>(&payload).ok())
        .map(|raw| crate::mime::unsubscribe_metadata(&raw.payload));
    Ok(refreshed.unwrap_or(cached))
}

fn unsubscribe_method_name(method: &UnsubscribeMethod) -> &'static str {
    match method {
        UnsubscribeMethod::OneClick => "oneClick",
        UnsubscribeMethod::Mailto => "mailto",
        UnsubscribeMethod::Web => "web",
    }
}

/// zstd-compresses message body text for the `body_html_z`/`body_text_z`
/// columns. Encoding an in-memory byte slice cannot meaningfully fail.
pub(super) fn compress_body(text: &str) -> Vec<u8> {
    zstd::stream::encode_all(text.as_bytes(), 3)
        .expect("zstd encoding of an in-memory byte slice cannot fail")
}

/// Writes a raw provider payload compressed, clearing any legacy plaintext.
pub(super) fn store_message_metadata(
    connection: &Connection,
    id: &str,
    payload: &str,
) -> DbResult<()> {
    connection.execute(
        "INSERT INTO message_metadata(id, payload, payload_z) VALUES (?1, '', ?2)
         ON CONFLICT(id) DO UPDATE SET payload = '', payload_z = excluded.payload_z",
        params![id, compress_body(payload)],
    )?;
    Ok(())
}

/// Prefers the compressed column when present (every row written after the
/// body-compression migration); falls back to the legacy plaintext column
/// for rows synced before it.
pub(crate) fn resolve_body(
    column_index: usize,
    legacy: String,
    compressed: Option<Vec<u8>>,
) -> rusqlite::Result<String> {
    match compressed {
        Some(bytes) => zstd::stream::decode_all(bytes.as_slice())
            .ok()
            .and_then(|buf| String::from_utf8(buf).ok())
            .ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    column_index,
                    rusqlite::types::Type::Blob,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "failed to decompress message body",
                    )),
                )
            }),
        None => Ok(legacy),
    }
}

#[cfg(test)]
#[path = "tests/messages.rs"]
mod tests;
