use serde::{Deserialize, Serialize};

/// A Markdown note. Daily notes have a `daily_date`, which is also their
/// title. `updated_at` and `trashed_at` are when this device saw the
/// change; they aren't synchronized. Deserialized only from local receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    /// Authored title when the displayed name is disambiguated locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authored_title: Option<String>,
    pub body: String,
    pub daily_date: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub trashed: bool,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub exclude_from_ai: bool,
    pub trashed_at: Option<String>,
}

/// The outcome of saving an edit. `saved` is false when the note changed
/// (or was deleted) after the edit started; `note` is then the note as it
/// is now, and nothing was written. For a day without a note, saving an
/// empty body saves nothing and `note` is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSave {
    pub saved: bool,
    pub note: Option<Note>,
    /// After a rename, how links in other notes followed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relink: Option<NoteRelink>,
}

/// What renaming a note did to links in other notes: how many notes now
/// link to the new title, and the titles of notes that keep the old link
/// because changing them would pass the sync size limit or settle a
/// conflict nobody chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRelink {
    pub updated: usize,
    pub kept_old_link: Vec<String>,
}

/// A note named in a link or a title picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteTitle {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
}

/// A note as the note list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub preview: String,
    pub updated_at: String,
    /// When this device last opened the note.
    pub visited_at: Option<String>,
    pub starred: bool,
    pub trashed_at: Option<String>,
}

/// Which note lifecycle states a search includes. Omitted scopes keep active-only search.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteSearchScope {
    #[default]
    Active,
    All,
    Trash,
    Starred,
    Published,
}

/// A note matching a search, with the matching text marked by U+0001 and
/// U+0002 as in mail search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSearchHit {
    pub trashed: bool,
    pub starred: bool,
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub match_snippet: String,
}

/// Another note's link to this one, with the line it sits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteBacklink {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<crate::note_entities::NoteReference>,
    pub note_id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub context: String,
}

/// A note's links in both directions: notes that link here, the titles
/// this note links to that no note has yet, and all the titles it links to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteLinks {
    pub backlinks: Vec<NoteBacklink>,
    pub unlinked: Vec<String>,
    /// Every title this note links to, once each, in order.
    pub links: Vec<String>,
}

/// How much of the space set aside for notes in a sync snapshot they use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotesStorage {
    pub used_bytes: u64,
    pub limit_bytes: u64,
    /// Files attached to notes. They sync apart from the snapshot, so they
    /// don't count toward `limit_bytes`.
    pub attachment_count: u64,
    pub attachment_bytes: u64,
}

/// A file attached to a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteAttachment {
    pub id: String,
    pub note_id: String,
    pub name: String,
    pub mime_type: String,
    pub size: u64,
    /// Whether the file is a raster image a note shows in place.
    pub image: bool,
    /// Whether this device has the file. Another device's file is
    /// unavailable until sync downloads it.
    pub available: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateNoteRequest {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoteRequest {
    pub id: String,
    pub title: String,
    pub body: String,
    /// The `updatedAt` of the version the edit started from.
    pub expected_updated_at: String,
}
