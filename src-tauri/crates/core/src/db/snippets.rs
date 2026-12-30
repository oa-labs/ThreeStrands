//! Snippet template persistence.

use super::DatabaseError;
use super::{Database, DbResult};
use crate::models::Snippet;
use chrono::Utc;
use rusqlite::params;
use uuid::Uuid;

impl Database {
    pub fn list_snippets(&self) -> DbResult<Vec<Snippet>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT id, name, body, created_at FROM snippets ORDER BY name COLLATE NOCASE",
            )?;
            let rows = statement.query_map([], snippet_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn create_snippet(&self, name: &str, body: &str) -> DbResult<Snippet> {
        let name = name.trim();
        let body = body.trim();
        validate_snippet_fields(name, body)?;
        let id = Uuid::new_v4().to_string();
        let created_at = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            insert_snippet_row(connection, &id, name, body, &created_at)
        })?;
        Ok(Snippet {
            id,
            name: name.to_string(),
            body: body.to_string(),
            created_at,
        })
    }

    pub fn update_snippet(&self, id: &str, name: &str, body: &str) -> DbResult<Snippet> {
        let name = name.trim();
        let body = body.trim();
        validate_snippet_fields(name, body)?;
        self.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE snippets SET name = ?1, body = ?2 WHERE id = ?3",
                params![name, body, id],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Snippet"));
            }
            Ok(connection.query_row(
                "SELECT id, name, body, created_at FROM snippets WHERE id = ?1",
                [id],
                snippet_from_row,
            )?)
        })
    }

    pub fn delete_snippet(&self, id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute("DELETE FROM snippets WHERE id = ?1", [id])?;
            Ok(())
        })
    }
}

fn validate_snippet_fields(name: &str, body: &str) -> DbResult<()> {
    if name.is_empty() {
        return Err(DatabaseError::invalid("Snippet name cannot be empty"));
    }
    if body.is_empty() {
        return Err(DatabaseError::invalid("Snippet body cannot be empty"));
    }
    threestrands_sync_protocol::EntityType::Snippet
        .validate_payload(&serde_json::json!({ "name": name, "body": body }))
        .map_err(|error| match error.as_str() {
            "name is invalid" => DatabaseError::invalid(format!(
                "Snippet name is too long (at most {} characters).",
                threestrands_sync_protocol::MAX_SNIPPET_NAME_CHARS
            )),
            "body is invalid" | "The snippet body is too long to sync" => DatabaseError::invalid(
                "This snippet is too long to sync. Shorten it to save your changes.",
            ),
            _ => DatabaseError::invalid(error),
        })
}

fn snippet_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Snippet> {
    Ok(Snippet {
        id: row.get(0)?,
        name: row.get(1)?,
        body: row.get(2)?,
        created_at: row.get(3)?,
    })
}

impl Database {
    /// Stores a snippet another device wrote. An existing row keeps its
    /// `created_at`; `updated_at` records when it arrived here.
    pub fn upsert_synced_snippet(&self, item: Snippet) -> DbResult<()> {
        validate_snippet_fields(item.name.trim(), item.body.trim())?;
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO snippets(id,name,body,created_at,updated_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET name=excluded.name,body=excluded.body,updated_at=excluded.updated_at",
                params![item.id, item.name, item.body, item.created_at, Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
    }

    /// Removes a snippet another device deleted.
    pub fn delete_synced_snippet(&self, id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute("DELETE FROM snippets WHERE id=?1", [id])?;
            Ok(())
        })
    }
}

/// Stores a new snippet row. Used by local creation and settings import.
pub(super) fn insert_snippet_row(
    connection: &rusqlite::Connection,
    id: &str,
    name: &str,
    body: &str,
    created_at: &str,
) -> DbResult<()> {
    connection.execute(
        "INSERT INTO snippets(id, name, body, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![id, name, body, created_at],
    )?;
    Ok(())
}

/// Settings import: clears every snippet before the file's are added.
pub(super) fn delete_all_snippets(connection: &rusqlite::Connection) -> DbResult<()> {
    connection.execute("DELETE FROM snippets", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use threestrands_sync_protocol::{
        snippet_body_bytes, MAX_SNIPPET_BODY_BYTES, MAX_SNIPPET_BODY_CHARS, MAX_SNIPPET_NAME_CHARS,
    };

    #[test]
    fn create_and_update_snippet_enforce_empty_char_and_byte_limits() {
        let db = Database::open_memory();
        assert_eq!(
            db.create_snippet("   ", "body").unwrap_err().to_string(),
            "Snippet name cannot be empty"
        );
        assert_eq!(
            db.create_snippet("name", "   ").unwrap_err().to_string(),
            "Snippet body cannot be empty"
        );

        let long_name = "n".repeat(MAX_SNIPPET_NAME_CHARS + 1);
        assert!(db.create_snippet(&long_name, "body").is_err());

        let ascii_over = "a".repeat(MAX_SNIPPET_BODY_CHARS + 1);
        assert!(db.create_snippet("ascii", &ascii_over).is_err());

        let emoji_over = "😀".repeat(30_000);
        assert!(db.create_snippet("emoji", &emoji_over).is_err());
        assert!(db.list_snippets().unwrap().is_empty());

        let ascii_at_limit = "a".repeat(MAX_SNIPPET_BODY_CHARS);
        let created = db.create_snippet("ok", &ascii_at_limit).unwrap();
        assert_eq!(created.body.len(), MAX_SNIPPET_BODY_CHARS);

        // Exact MAX_SNIPPET_BODY_BYTES JSON encoding (2 quotes + 24,575 * 4 + 2).
        let emoji_at_limit = format!("{}aa", "😀".repeat(24_575));
        assert_eq!(snippet_body_bytes(&emoji_at_limit), MAX_SNIPPET_BODY_BYTES);
        let updated = db
            .update_snippet(&created.id, "updated", &emoji_at_limit)
            .unwrap();
        assert_eq!(updated.body, emoji_at_limit);

        // Failed update leaves existing row unchanged.
        assert!(db
            .update_snippet(&created.id, "broken", &emoji_over)
            .is_err());
        assert!(db.update_snippet(&created.id, &long_name, "short").is_err());
        let stored = db.list_snippets().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].name, "updated");
        assert_eq!(stored[0].body, emoji_at_limit);
    }

    #[test]
    fn upsert_synced_snippet_enforces_empty_and_length_limits() {
        let db = Database::open_memory();
        let make = |name: &str, body: &str| Snippet {
            id: "s1".into(),
            name: name.into(),
            body: body.into(),
            created_at: "2026-11-25T10:00:00Z".into(),
        };
        assert!(db.upsert_synced_snippet(make("   ", "body")).is_err());
        assert!(db.upsert_synced_snippet(make("name", "   ")).is_err());
        assert!(db
            .upsert_synced_snippet(make(&"n".repeat(MAX_SNIPPET_NAME_CHARS + 1), "body"))
            .is_err());
        assert!(db
            .upsert_synced_snippet(make("name", &"a".repeat(MAX_SNIPPET_BODY_CHARS + 1)))
            .is_err());
        assert!(db.list_snippets().unwrap().is_empty());
        db.upsert_synced_snippet(make("ok", "hello")).unwrap();
        assert_eq!(db.list_snippets().unwrap().len(), 1);
    }
}
