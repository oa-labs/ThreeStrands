use rusqlite::{params, OptionalExtension, Row};

use super::{serialization_error, Database, DatabaseError, DbResult};
use crate::note_publishing::{Destination, Publication};

fn row_to_publication(row: &Row<'_>) -> rusqlite::Result<Publication> {
    Ok(Publication {
        note_id: row.get(0)?,
        page_id: row.get(1)?,
        url: row.get(2)?,
        title: row.get(3)?,
        published_at: row.get(4)?,
        filebase_pins: serde_json::from_str(&row.get::<_, String>(5)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}

impl Database {
    pub(crate) fn note_publishing_destination(&self) -> DbResult<Option<(Destination, String)>> {
        self.with_connection(|connection| {
            let row: Option<(String, String)> = connection
                .query_row(
                    "SELECT config_json, credential_id FROM note_publishing_destination WHERE id=1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            row.map(|(config, credential_id)| {
                let destination = serde_json::from_str(&config).map_err(serialization_error)?;
                Ok((destination, credential_id))
            })
            .transpose()
        })
    }

    pub(crate) fn store_note_publishing_destination(
        &self,
        destination: &Destination,
        credential_id: &str,
    ) -> DbResult<()> {
        let config = serde_json::to_string(destination).map_err(serialization_error)?;
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO note_publishing_destination(id, config_json, credential_id)
                 VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET
                     config_json=excluded.config_json, credential_id=excluded.credential_id",
                params![config, credential_id],
            )?;
            Ok(())
        })
    }

    pub(crate) fn note_publications(&self) -> DbResult<Vec<Publication>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT note_id, page_id, url, title, published_at, filebase_pins FROM note_publications
                 ORDER BY published_at DESC, title, note_id",
            )?;
            let rows = statement.query_map([], row_to_publication)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub(crate) fn note_publication(&self, note_id: &str) -> DbResult<Option<Publication>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT note_id, page_id, url, title, published_at, filebase_pins
                     FROM note_publications WHERE note_id=?1",
                    [note_id],
                    row_to_publication,
                )
                .optional()?)
        })
    }

    pub(crate) fn reserve_note_publication(&self, publication: &Publication) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO note_publications(note_id, page_id, url, title) VALUES (?1, ?2, ?3, ?4)",
                params![publication.note_id, publication.page_id, publication.url, publication.title],
            )?;
            Ok(())
        })
    }

    pub(crate) fn store_filebase_publication_progress(
        &self,
        publication: &Publication,
    ) -> DbResult<()> {
        let pins =
            serde_json::to_string(&publication.filebase_pins).map_err(serialization_error)?;
        self.with_connection(|connection| {
            let rows = connection.execute(
                "UPDATE note_publications SET url=?1, filebase_pins=?2 WHERE note_id=?3 AND page_id=?4",
                params![publication.url, pins, publication.note_id, publication.page_id],
            )?;
            if rows == 0 {
                return Err(DatabaseError::NotFound("Published note"));
            }
            Ok(())
        })
    }

    pub(crate) fn complete_note_publication(&self, publication: &Publication) -> DbResult<()> {
        self.with_connection(|connection| {
            let rows = connection.execute(
                "UPDATE note_publications SET title=?1, published_at=?2 WHERE note_id=?3 AND page_id=?4",
                params![publication.title, publication.published_at, publication.note_id, publication.page_id],
            )?;
            if rows == 0 {
                return Err(DatabaseError::NotFound("Published note"));
            }
            Ok(())
        })
    }

    pub(crate) fn remove_note_publication(&self, note_id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute("DELETE FROM note_publications WHERE note_id=?1", [note_id])?;
            Ok(())
        })
    }
}
