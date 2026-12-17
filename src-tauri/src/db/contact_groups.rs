//! Named contact groups: global sets of saved contacts.
//!
//! A group replicates as one record whose membership is one field per
//! member (`member:<contact id>` = `true`), so devices that add or remove
//! different members concurrently merge without a conflict. A removed
//! member's field is written as unset. The local `updated_at` is never
//! replicated, so unrelated edits on two devices don't collide on it. A
//! group's color and icon replicate as plain fields present only when set;
//! clearing one names the field so its absence unsets it on peers.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::DatabaseError;
use super::{Database, DbResult};
use crate::models::{
    ContactGroup, ContactGroupRecipients, ContactProfile, GroupRecipient, SaveContactRequest,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

pub(crate) const MAX_CONTACT_GROUPS: usize = 200;
pub(crate) const MAX_GROUP_MEMBERS: usize = threestrands_sync_protocol::MAX_CONTACT_GROUP_MEMBERS;
pub(crate) const MAX_GROUP_NAME: usize = 100;
use threestrands_sync_protocol::CONTACT_GROUP_MEMBER_PREFIX as MEMBER_FIELD_PREFIX;

/// What a group write changed, so the caller replicates exactly those fields.
#[derive(Debug)]
pub struct ContactGroupWrite {
    pub group: ContactGroup,
    /// Sync record fields this write set or unset.
    pub fields: BTreeSet<String>,
    /// Contacts saved along the way: mail-derived contacts and typed
    /// addresses that had no saved contact yet.
    pub saved_contacts: Vec<ContactProfile>,
}

pub(crate) fn member_field(contact_id: &str) -> String {
    format!("{MEMBER_FIELD_PREFIX}{contact_id}")
}

pub(crate) fn validate_group_name(name: &str) -> DbResult<String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_GROUP_NAME
        || name.chars().any(char::is_control)
    {
        return Err(DatabaseError::invalid(format!(
            "Group names must be between 1 and {MAX_GROUP_NAME} characters"
        )));
    }
    Ok(name.to_string())
}

/// The fixed color and icon ids a group may carry, from the vocabulary the
/// frontend shares (`src/contactGroupStyles.json`, embedded at compile
/// time). A parse failure yields no known ids — local writes then reject
/// every style and synced styles store as unset — rather than panicking.
#[derive(Debug, Default)]
struct GroupStyleVocabulary {
    colors: Vec<String>,
    icons: Vec<String>,
}

#[derive(Deserialize)]
struct GroupStyleVocabularyFile {
    colors: Vec<String>,
    icons: Vec<GroupStyleIconFile>,
}

#[derive(Deserialize)]
struct GroupStyleIconFile {
    id: String,
}

static GROUP_STYLE_VOCABULARY: LazyLock<GroupStyleVocabulary> = LazyLock::new(|| {
    let file: GroupStyleVocabularyFile = serde_json::from_str(include_str!(
        "../../../src/contactGroupStyles.json"
    ))
    .unwrap_or(GroupStyleVocabularyFile {
        colors: Vec::new(),
        icons: Vec::new(),
    });
    GroupStyleVocabulary {
        colors: file.colors,
        icons: file.icons.into_iter().map(|icon| icon.id).collect(),
    }
});

/// A local write's group color: only a vocabulary id, with an empty id
/// meaning the default (`None`). Used by create, update, and settings
/// import — the strict paths.
pub(crate) fn normalize_group_color(color: Option<&str>) -> DbResult<Option<String>> {
    let Some(color) = color.filter(|color| !color.is_empty()) else {
        return Ok(None);
    };
    if GROUP_STYLE_VOCABULARY
        .colors
        .iter()
        .any(|known| known == color)
    {
        Ok(Some(color.to_string()))
    } else {
        Err(DatabaseError::invalid("That group color isn't available"))
    }
}

/// A local write's group icon; see [`normalize_group_color`].
pub(crate) fn normalize_group_icon(icon: Option<&str>) -> DbResult<Option<String>> {
    let Some(icon) = icon.filter(|icon| !icon.is_empty()) else {
        return Ok(None);
    };
    if GROUP_STYLE_VOCABULARY
        .icons
        .iter()
        .any(|known| known == icon)
    {
        Ok(Some(icon.to_string()))
    } else {
        Err(DatabaseError::invalid("That group icon isn't available"))
    }
}

/// The stored form of a synced group color: the id when this build knows
/// it, otherwise `None`. A newer build's new id must not fail this build —
/// it simply shows the default look.
pub(crate) fn known_group_color(color: &str) -> Option<String> {
    normalize_group_color(Some(color)).ok().flatten()
}

/// The stored form of a synced group icon; see [`known_group_color`].
pub(crate) fn known_group_icon(icon: &str) -> Option<String> {
    normalize_group_icon(Some(icon)).ok().flatten()
}

fn group_by_id(connection: &Connection, id: &str) -> DbResult<Option<ContactGroup>> {
    let row = connection
        .query_row(
            "SELECT id,name,color,icon,created_at,updated_at FROM contact_groups WHERE id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((id, name, color, icon, created_at, updated_at)) = row else {
        return Ok(None);
    };
    let member_ids = present_member_ids(connection, &id)?;
    Ok(Some(ContactGroup {
        id,
        name,
        member_ids,
        color,
        icon,
        created_at,
        updated_at,
    }))
}

/// Members whose contact is on this device, by name.
fn present_member_ids(connection: &Connection, group_id: &str) -> DbResult<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT m.contact_id FROM contact_group_members m JOIN contacts c ON c.id=m.contact_id
         WHERE m.group_id=?1 ORDER BY c.display_name IS NULL, c.display_name COLLATE NOCASE, c.id",
    )?;
    let rows = statement.query_map([group_id], |row| row.get(0))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

/// Every stored member, including ones whose contact hasn't synced here yet.
fn stored_member_ids(connection: &Connection, group_id: &str) -> DbResult<BTreeSet<String>> {
    let mut statement =
        connection.prepare("SELECT contact_id FROM contact_group_members WHERE group_id=?1")?;
    let rows = statement.query_map([group_id], |row| row.get(0))?;
    rows.collect::<Result<BTreeSet<_>, _>>().map_err(Into::into)
}

fn ensure_unique_name(
    connection: &Connection,
    name: &str,
    except_id: Option<&str>,
) -> DbResult<()> {
    let mut statement = connection.prepare("SELECT id,name FROM contact_groups")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let folded = name.to_lowercase();
    for row in rows {
        let (id, existing) = row?;
        if Some(id.as_str()) != except_id && existing.to_lowercase() == folded {
            return Err(DatabaseError::invalid(format!(
                "A group named \u{201c}{existing}\u{201d} already exists"
            )));
        }
    }
    Ok(())
}

impl Database {
    pub fn list_contact_groups(&self) -> DbResult<Vec<ContactGroup>> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare("SELECT id FROM contact_groups ORDER BY name COLLATE NOCASE, id")?;
            let ids = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            ids.iter()
                .filter_map(|id| group_by_id(connection, id).transpose())
                .collect()
        })
    }

    pub fn get_contact_group(&self, id: &str) -> DbResult<Option<ContactGroup>> {
        self.with_connection(|connection| group_by_id(connection, id))
    }

    /// Creates a group, optionally with its first members (see
    /// [`Self::add_contact_group_members`] for how members are resolved)
    /// and an optional color and icon. An empty style id is the default.
    pub fn create_contact_group(
        &self,
        name: &str,
        contact_ids: &[String],
        emails: &[String],
        color: Option<&str>,
        icon: Option<&str>,
    ) -> DbResult<ContactGroupWrite> {
        let name = validate_group_name(name)?;
        let color = normalize_group_color(color)?;
        let icon = normalize_group_icon(icon)?;
        let has_color = color.is_some();
        let has_icon = icon.is_some();
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        self.with_transaction(|tx| {
            let count: i64 =
                tx.query_row("SELECT COUNT(*) FROM contact_groups", [], |row| row.get(0))?;
            if count as usize >= MAX_CONTACT_GROUPS {
                return Err(DatabaseError::invalid(format!(
                    "You can have at most {MAX_CONTACT_GROUPS} groups"
                )));
            }
            ensure_unique_name(tx, &name, None)?;
            tx.execute(
                "INSERT INTO contact_groups(id,name,color,icon,created_at,updated_at) \
                 VALUES(?1,?2,?3,?4,?5,?5)",
                params![id, name, color, icon, now],
            )?;
            Ok(())
        })?;
        let mut write = if contact_ids.is_empty() && emails.is_empty() {
            ContactGroupWrite {
                group: self
                    .get_contact_group(&id)?
                    .ok_or(DatabaseError::NotFound("Saved group"))?,
                fields: BTreeSet::new(),
                saved_contacts: Vec::new(),
            }
        } else {
            match self.add_contact_group_members(&id, contact_ids, emails) {
                Ok(write) => write,
                Err(error) => {
                    self.delete_contact_group(&id)?;
                    return Err(error);
                }
            }
        };
        write
            .fields
            .extend(["id", "name", "createdAt"].map(String::from));
        if has_color {
            write.fields.insert("color".to_string());
        }
        if has_icon {
            write.fields.insert("icon".to_string());
        }
        Ok(write)
    }

    /// Sets a group's name, color, and icon together (`None` restores that
    /// style's default). Only fields whose value actually changed are named
    /// for replication; a cleared style is named so its absence from the
    /// record unsets it on peers. Name uniqueness follows rename.
    pub fn update_contact_group(
        &self,
        id: &str,
        name: &str,
        color: Option<&str>,
        icon: Option<&str>,
    ) -> DbResult<ContactGroupWrite> {
        let name = validate_group_name(name)?;
        let color = normalize_group_color(color)?;
        let icon = normalize_group_icon(icon)?;
        let fields = self.with_transaction(|tx| {
            let current = tx
                .query_row(
                    "SELECT name,color,icon FROM contact_groups WHERE id=?1",
                    [id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    },
                )
                .optional()?;
            let Some((current_name, current_color, current_icon)) = current else {
                return Err(DatabaseError::NotFound("Group"));
            };
            ensure_unique_name(tx, &name, Some(id))?;
            let mut fields = BTreeSet::new();
            if current_name != name {
                fields.insert("name".to_string());
            }
            if current_color != color {
                fields.insert("color".to_string());
            }
            if current_icon != icon {
                fields.insert("icon".to_string());
            }
            if !fields.is_empty() {
                tx.execute(
                    "UPDATE contact_groups SET name=?1,color=?2,icon=?3,updated_at=?4 \
                     WHERE id=?5",
                    params![name, color, icon, Utc::now().to_rfc3339(), id],
                )?;
            }
            Ok(fields)
        })?;
        Ok(ContactGroupWrite {
            group: self
                .get_contact_group(id)?
                .ok_or(DatabaseError::NotFound("Group"))?,
            fields,
            saved_contacts: Vec::new(),
        })
    }

    pub fn rename_contact_group(&self, id: &str, name: &str) -> DbResult<ContactGroupWrite> {
        let group = self
            .get_contact_group(id)?
            .ok_or(DatabaseError::NotFound("Group"))?;
        self.update_contact_group(id, name, group.color.as_deref(), group.icon.as_deref())
    }

    /// Adds contacts to a group. A mail-derived contact (`derived:<email>`)
    /// is saved first, and a typed address with no saved contact becomes a
    /// new contact, so every member is a saved contact.
    pub fn add_contact_group_members(
        &self,
        id: &str,
        contact_ids: &[String],
        emails: &[String],
    ) -> DbResult<ContactGroupWrite> {
        if contact_ids.len() + emails.len() > MAX_GROUP_MEMBERS {
            return Err(DatabaseError::invalid(format!(
                "A group can have at most {MAX_GROUP_MEMBERS} members"
            )));
        }
        if self.get_contact_group(id)?.is_none() {
            return Err(DatabaseError::NotFound("Group"));
        }
        let mut saved_contacts = Vec::new();
        let mut resolved = Vec::new();
        for contact_id in contact_ids {
            let saved = self.ensure_saved_contact(contact_id)?;
            if contact_id.starts_with("derived:") {
                saved_contacts.extend(self.get_contact_profile(&saved)?);
            }
            resolved.push(saved);
        }
        for raw in emails {
            let email = raw.trim().to_ascii_lowercase();
            if !email.contains('@') || email.len() > 320 || email.chars().any(char::is_whitespace) {
                return Err(DatabaseError::invalid(format!(
                    "\u{201c}{}\u{201d} isn't a valid email address",
                    raw.trim()
                )));
            }
            if let Some(owner) = self
                .contact_ids_for_addresses(std::slice::from_ref(&email))?
                .remove(&email)
            {
                resolved.push(owner);
                continue;
            }
            let profile = self.save_contact_profile(&SaveContactRequest {
                id: None,
                display_name: None,
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: vec![email],
                birthday: None,
                keep_in_touch: None,
                time_zone: None,
            })?;
            resolved.push(profile.id.clone());
            saved_contacts.push(profile);
        }
        let fields = self.with_transaction(|tx| {
            let existing = stored_member_ids(tx, id)?;
            let added = resolved
                .iter()
                .filter(|member| !existing.contains(*member))
                .cloned()
                .collect::<BTreeSet<_>>();
            if existing.len() + added.len() > MAX_GROUP_MEMBERS {
                return Err(DatabaseError::invalid(format!(
                    "A group can have at most {MAX_GROUP_MEMBERS} members"
                )));
            }
            for member in &added {
                insert_group_member(tx, id, member)?;
            }
            if !added.is_empty() {
                tx.execute(
                    "UPDATE contact_groups SET updated_at=?1 WHERE id=?2",
                    params![Utc::now().to_rfc3339(), id],
                )?;
            }
            Ok(added.iter().map(|member| member_field(member)).collect())
        })?;
        Ok(ContactGroupWrite {
            group: self
                .get_contact_group(id)?
                .ok_or(DatabaseError::NotFound("Group"))?,
            fields,
            saved_contacts,
        })
    }

    pub fn remove_contact_group_members(
        &self,
        id: &str,
        contact_ids: &[String],
    ) -> DbResult<ContactGroupWrite> {
        let fields = self.with_transaction(|tx| {
            if group_by_id(tx, id)?.is_none() {
                return Err(DatabaseError::NotFound("Group"));
            }
            let mut fields = BTreeSet::new();
            for member in contact_ids {
                if tx.execute(
                    "DELETE FROM contact_group_members WHERE group_id=?1 AND contact_id=?2",
                    params![id, member],
                )? > 0
                {
                    fields.insert(member_field(member));
                }
            }
            if !fields.is_empty() {
                tx.execute(
                    "UPDATE contact_groups SET updated_at=?1 WHERE id=?2",
                    params![Utc::now().to_rfc3339(), id],
                )?;
            }
            Ok(fields)
        })?;
        Ok(ContactGroupWrite {
            group: self
                .get_contact_group(id)?
                .ok_or(DatabaseError::NotFound("Group"))?,
            fields,
            saved_contacts: Vec::new(),
        })
    }

    /// Deletes a group. Its contacts are untouched.
    pub fn delete_contact_group(&self, id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute("DELETE FROM contact_groups WHERE id=?1", [id])?;
            Ok(())
        })
    }

    /// Groups that list `contact_id`, so deleting the contact can replicate
    /// each group's lost member.
    pub fn contact_group_ids_for_contact(&self, contact_id: &str) -> DbResult<Vec<String>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT group_id FROM contact_group_members WHERE contact_id=?1 ORDER BY group_id",
            )?;
            let rows = statement.query_map([contact_id], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// Every group with its present members, in member order, each with
    /// the primary address compose sends to.
    pub fn list_contact_group_recipients(&self) -> DbResult<Vec<ContactGroupRecipients>> {
        let groups = self.list_contact_groups()?;
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT c.display_name,(SELECT json_group_array(email) FROM (SELECT a.email FROM contact_addresses a WHERE a.contact_id=c.id ORDER BY a.position,a.email))
                 FROM contacts c WHERE c.id=?1",
            )?;
            groups
                .into_iter()
                .map(|group| {
                    let ContactGroup {
                        id,
                        name,
                        color,
                        icon,
                        member_ids,
                        ..
                    } = group;
                    let mut members = Vec::with_capacity(member_ids.len());
                    for contact_id in member_ids {
                        let row = statement
                            .query_row([&contact_id], |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?)))
                            .optional()?;
                        let Some((display_name, addresses)) = row else { continue };
                        let addresses: Vec<String> = serde_json::from_str(&addresses).unwrap_or_default();
                        let Some(email) = addresses.first().cloned() else { continue };
                        members.push(GroupRecipient { contact_id, display_name, email, addresses });
                    }
                    Ok(ContactGroupRecipients {
                        id,
                        name,
                        color,
                        icon,
                        members,
                    })
                })
                .collect()
        })
    }

    pub(crate) fn list_contact_group_ids(&self) -> DbResult<Vec<String>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare("SELECT id FROM contact_groups ORDER BY id")?;
            let rows = statement.query_map([], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// The group's complete sync record, with every stored member.
    pub(crate) fn contact_group_record(&self, id: &str) -> DbResult<Option<Value>> {
        self.with_connection(|connection| contact_group_record_on(connection, id))
    }

    /// Materializes a resolved group record. Membership is replaced by the
    /// record's `member:*` fields; the name is not checked for uniqueness,
    /// since two devices may each have created the same name. A color or
    /// icon this build doesn't know (or that isn't a string) stores as
    /// unset, never as an error.
    pub(crate) fn upsert_synced_contact_group(&self, id: &str, payload: &Value) -> DbResult<()> {
        let name = payload
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| DatabaseError::corrupt("A synced group has no name"))?;
        let color = payload
            .get("color")
            .and_then(Value::as_str)
            .and_then(known_group_color);
        let icon = payload
            .get("icon")
            .and_then(Value::as_str)
            .and_then(known_group_icon);
        let now = Utc::now().to_rfc3339();
        let created_at = payload
            .get("createdAt")
            .and_then(Value::as_str)
            .unwrap_or(&now)
            .to_string();
        let members = payload
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, value)| value.as_bool() == Some(true))
            .filter_map(|(field, _)| field.strip_prefix(MEMBER_FIELD_PREFIX))
            .filter(|member| !member.is_empty())
            .take(MAX_GROUP_MEMBERS)
            .collect::<Vec<_>>();
        self.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO contact_groups(id,name,color,icon,created_at,updated_at) \
                 VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name,color=excluded.color,\
                 icon=excluded.icon,created_at=excluded.created_at,updated_at=excluded.updated_at",
                params![id, name, color, icon, created_at, now],
            )?;
            tx.execute("DELETE FROM contact_group_members WHERE group_id=?1", [id])?;
            for member in &members {
                insert_group_member(tx, id, member)?;
            }
            Ok(())
        })
    }
}

pub(super) fn contact_group_record_on(
    connection: &Connection,
    id: &str,
) -> DbResult<Option<Value>> {
    let row = connection
        .query_row(
            "SELECT name,color,icon,created_at FROM contact_groups WHERE id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((name, color, icon, created_at)) = row else {
        return Ok(None);
    };
    let mut record = Map::new();
    record.insert("id".into(), Value::String(id.to_string()));
    record.insert("name".into(), Value::String(name));
    if let Some(color) = color.filter(|color| !color.is_empty()) {
        record.insert("color".into(), Value::String(color));
    }
    if let Some(icon) = icon.filter(|icon| !icon.is_empty()) {
        record.insert("icon".into(), Value::String(icon));
    }
    record.insert("createdAt".into(), Value::String(created_at));
    for member in stored_member_ids(connection, id)? {
        record.insert(member_field(&member), Value::Bool(true));
    }
    Ok(Some(Value::Object(record)))
}

/// Adds one member to a group. Used by local edits, synced groups, and
/// settings import.
pub(super) fn insert_group_member(
    connection: &rusqlite::Connection,
    group_id: &str,
    contact_id: &str,
) -> DbResult<()> {
    connection.execute(
        "INSERT INTO contact_group_members(group_id,contact_id) VALUES(?1,?2)",
        params![group_id, contact_id],
    )?;
    Ok(())
}

/// Settings import: clears every group and membership before the file's are
/// added.
pub(super) fn delete_all_contact_groups(connection: &rusqlite::Connection) -> DbResult<()> {
    connection.execute("DELETE FROM contact_groups", [])?;
    connection.execute("DELETE FROM contact_group_members", [])?;
    Ok(())
}

/// Settings import: adds one group from the file, without its members.
/// The style was already validated before any SQLite change; an empty id
/// still normalizes to unset here.
pub(super) fn insert_imported_group(
    connection: &rusqlite::Connection,
    group: &crate::transfer::TransferContactGroup,
    now: &str,
) -> DbResult<()> {
    let color = normalize_group_color(group.color.as_deref())?;
    let icon = normalize_group_icon(group.icon.as_deref())?;
    connection.execute(
        "INSERT INTO contact_groups(id,name,color,icon,created_at,updated_at) \
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            group.id,
            group.name.trim(),
            color,
            icon,
            group.created_at,
            now
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(database: &Database, name: &str, email: &str) -> String {
        database
            .save_contact_profile(&SaveContactRequest {
                id: None,
                display_name: Some(name.into()),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: vec![email.into()],
                birthday: None,
                keep_in_touch: None,
                time_zone: None,
            })
            .unwrap()
            .id
    }

    #[test]
    fn group_timeline_pages_distinct_conversations_with_current_members_and_account_scope() {
        use crate::db::test_support::{database, message};
        let database = database();
        database.adopt_account("you@example.com").unwrap();
        database.adopt_account("other@example.com").unwrap();
        let ada = contact(&database, "Ada", "ada@example.com");
        let zed = contact(&database, "Zed", "zed@example.com");
        database.with_connection(|connection| {
            connection.execute("INSERT INTO contact_addresses(contact_id,email,position) VALUES(?1,'alias@example.com',1)", [&ada])?;
            Ok(())
        }).unwrap();
        let group = database
            .create_contact_group("Board", &[ada.clone(), zed.clone()], &[], None, None)
            .unwrap()
            .group;
        let empty = database
            .create_contact_group("Empty", &[], &[], None, None)
            .unwrap()
            .group;
        let mut sent = message(
            "group-sent",
            "group-thread",
            "2026-10-01T12:00:00Z",
            "sent to both members",
        );
        sent.from = "you@example.com".into();
        sent.to = vec!["ADA@example.com".into(), "zed@example.com".into()];
        let mut received = message(
            "group-reply",
            "group-thread",
            "2026-10-03T12:00:00Z",
            "member reply",
        );
        received.from = "alias@example.com".into();
        received.to = vec!["you@example.com".into()];
        database
            .upsert_thread("you@example.com", &[sent, received])
            .unwrap();
        let mut other = message(
            "group-other",
            "other-thread",
            "2026-10-02T12:00:00Z",
            "other account",
        );
        other.from = "ada@example.com".into();
        other.to = vec!["other@example.com".into()];
        database
            .upsert_thread("other@example.com", &[other])
            .unwrap();
        let mut outgoing = message(
            "group-outgoing",
            "sent-thread",
            "2026-10-04T12:00:00Z",
            "sent using group",
        );
        outgoing.from = "you@example.com".into();
        outgoing.to = vec!["ada@example.com".into(), "zed@example.com".into()];
        database
            .upsert_thread("you@example.com", &[outgoing])
            .unwrap();
        let unrelated = message(
            "unrelated",
            "unrelated-thread",
            "2026-10-05T12:00:00Z",
            "not a member",
        );
        database
            .upsert_thread("you@example.com", &[unrelated])
            .unwrap();

        let all = database
            .contact_group_timeline(&group.id, 0, 20, None)
            .unwrap();
        assert_eq!(
            all.iter()
                .map(|item| item.thread_id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "you@example.com:sent-thread",
                "you@example.com:group-thread",
                "other@example.com:other-thread"
            ]
        );
        assert_eq!(all[1].contact_email, "alias@example.com");
        assert_eq!(all[1].sent_at, "2026-10-03T12:00:00Z");
        for (index, expected) in all.iter().enumerate() {
            let page = database
                .contact_group_timeline(&group.id, index, 1, None)
                .unwrap();
            assert_eq!(page.len(), 1);
            assert_eq!(page[0].thread_id, expected.thread_id);
        }
        assert!(database
            .contact_group_timeline(&group.id, 3, 1, None)
            .unwrap()
            .is_empty());
        assert_eq!(
            database
                .contact_group_timeline(&group.id, 0, 20, Some("you@example.com"))
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            database
                .contact_group_timeline(&group.id, 0, 20, Some("other@example.com"))
                .unwrap()
                .len(),
            1
        );
        assert!(database
            .contact_group_timeline(&empty.id, 0, 20, None)
            .unwrap()
            .is_empty());
        assert!(database
            .contact_group_timeline("missing", 0, 20, None)
            .unwrap()
            .is_empty());
        database
            .remove_contact_group_members(&group.id, &[ada])
            .unwrap();
        let remaining = database
            .contact_group_timeline(&group.id, 0, 20, None)
            .unwrap();
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[1].contact_email, "zed@example.com");
        assert_eq!(remaining[1].sent_at, "2026-10-01T12:00:00Z");
        database
            .remove_contact_group_members(&group.id, &[zed])
            .unwrap();
        assert!(database
            .contact_group_timeline(&group.id, 0, 20, None)
            .unwrap()
            .is_empty());
    }

    /// The embedded vocabulary is the frontend's file: every id it lists is
    /// accepted, so a parse failure (which leaves no known ids) can't pass.
    #[test]
    fn every_shared_style_id_is_accepted() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../../../src/contactGroupStyles.json")).unwrap();
        let colors = file["colors"].as_array().unwrap();
        let icons = file["icons"].as_array().unwrap();
        assert!(!colors.is_empty() && !icons.is_empty());
        for color in colors {
            let color = color.as_str().unwrap();
            assert_eq!(
                normalize_group_color(Some(color)).unwrap().as_deref(),
                Some(color)
            );
        }
        for icon in icons {
            let icon = icon["id"].as_str().unwrap();
            assert_eq!(
                normalize_group_icon(Some(icon)).unwrap().as_deref(),
                Some(icon)
            );
        }
    }

    #[test]
    fn groups_round_trip_with_members_listed_by_name() {
        let database = Database::open_memory();
        let zed = contact(&database, "Zed", "zed@example.com");
        let ada = contact(&database, "Ada", "ada@example.com");
        let write = database
            .create_contact_group("  Board  ", &[zed.clone(), ada.clone()], &[], None, None)
            .unwrap();
        assert_eq!(write.group.name, "Board");
        assert_eq!(write.group.member_ids, vec![ada.clone(), zed.clone()]);
        assert!(
            write.fields.contains("name")
                && write.fields.contains("createdAt")
                && write.fields.contains("id")
        );
        assert!(
            write.fields.contains(&member_field(&ada))
                && write.fields.contains(&member_field(&zed))
        );
        database
            .create_contact_group("alpha", &[], &[], None, None)
            .unwrap();
        let names = database
            .list_contact_groups()
            .unwrap()
            .into_iter()
            .map(|group| group.name)
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["alpha", "Board"]);
    }

    #[test]
    fn group_names_are_bounded_and_unique_ignoring_case() {
        let database = Database::open_memory();
        assert!(database
            .create_contact_group(" ", &[], &[], None, None)
            .is_err());
        assert!(database
            .create_contact_group(&"x".repeat(MAX_GROUP_NAME), &[], &[], None, None)
            .is_ok());
        assert!(database
            .create_contact_group(&"y".repeat(MAX_GROUP_NAME + 1), &[], &[], None, None)
            .is_err());
        assert!(database
            .create_contact_group("Bad\nname", &[], &[], None, None)
            .is_err());
        let board = database
            .create_contact_group("Board", &[], &[], None, None)
            .unwrap()
            .group;
        assert!(database
            .create_contact_group("BOARD", &[], &[], None, None)
            .unwrap_err()
            .to_string()
            .contains("already exists"));
        let other = database
            .create_contact_group("Family", &[], &[], None, None)
            .unwrap()
            .group;
        assert!(database.rename_contact_group(&other.id, "board").is_err());
        // Renaming a group to a different case of its own name is fine.
        let renamed = database.rename_contact_group(&board.id, "board").unwrap();
        assert_eq!(renamed.group.name, "board");
        assert_eq!(renamed.fields, BTreeSet::from(["name".to_string()]));
    }

    #[test]
    fn typed_addresses_reuse_an_owner_or_become_new_saved_contacts() {
        let database = Database::open_memory();
        let ada = contact(&database, "Ada", "ada@example.com");
        let group = database
            .create_contact_group("Board", &[], &[], None, None)
            .unwrap()
            .group;
        let write = database
            .add_contact_group_members(
                &group.id,
                &[],
                &[" ADA@example.com ".into(), "new@example.com".into()],
            )
            .unwrap();
        assert_eq!(write.saved_contacts.len(), 1);
        assert_eq!(
            write.saved_contacts[0].addresses,
            vec!["new@example.com".to_string()]
        );
        assert_eq!(write.group.member_ids.len(), 2);
        assert!(write.group.member_ids.contains(&ada));
        assert!(database
            .add_contact_group_members(&group.id, &[], &["not an address".into()])
            .is_err());
        // Re-adding an existing member changes nothing to replicate.
        let again = database
            .add_contact_group_members(&group.id, std::slice::from_ref(&ada), &[])
            .unwrap();
        assert!(again.fields.is_empty());
    }

    #[test]
    fn membership_is_bounded_at_the_limit() {
        let database = Database::open_memory();
        let group = database
            .create_contact_group("Everyone", &[], &[], None, None)
            .unwrap()
            .group;
        let emails = (0..MAX_GROUP_MEMBERS)
            .map(|index| format!("person{index}@example.com"))
            .collect::<Vec<_>>();
        let write = database
            .add_contact_group_members(&group.id, &[], &emails)
            .unwrap();
        assert_eq!(write.group.member_ids.len(), MAX_GROUP_MEMBERS);
        assert!(database
            .add_contact_group_members(&group.id, &[], &["one-more@example.com".into()])
            .is_err());
        let too_many = (0..=MAX_GROUP_MEMBERS)
            .map(|index| format!("x{index}@example.com"))
            .collect::<Vec<_>>();
        let other = database
            .create_contact_group("Too many", &[], &[], None, None)
            .unwrap()
            .group;
        assert!(database
            .add_contact_group_members(&other.id, &[], &too_many)
            .is_err());
    }

    #[test]
    fn removing_members_and_deleting_contacts_or_groups_keeps_the_rest() {
        let database = Database::open_memory();
        let ada = contact(&database, "Ada", "ada@example.com");
        let bob = contact(&database, "Bob", "bob@example.com");
        let group = database
            .create_contact_group("Board", &[ada.clone(), bob.clone()], &[], None, None)
            .unwrap()
            .group;
        let removed = database
            .remove_contact_group_members(&group.id, &[bob.clone(), "missing".into()])
            .unwrap();
        assert_eq!(removed.fields, BTreeSet::from([member_field(&bob)]));
        assert_eq!(removed.group.member_ids, vec![ada.clone()]);
        assert_eq!(
            database.contact_group_ids_for_contact(&ada).unwrap(),
            vec![group.id.clone()]
        );
        database.delete_contact_profile(&ada).unwrap();
        assert!(database
            .get_contact_group(&group.id)
            .unwrap()
            .unwrap()
            .member_ids
            .is_empty());
        assert!(database
            .contact_group_ids_for_contact(&ada)
            .unwrap()
            .is_empty());
        database.delete_contact_group(&group.id).unwrap();
        assert!(database.get_contact_group(&group.id).unwrap().is_none());
        assert!(database.get_contact_profile(&bob).unwrap().is_some());
    }

    #[test]
    fn group_recipients_send_to_each_members_primary_address() {
        let database = Database::open_memory();
        let ada = contact(&database, "Ada", "ada@work.example");
        let mut request = database.get_contact_profile(&ada).unwrap().unwrap();
        request.addresses = vec!["ada@home.example".into(), "ada@work.example".into()];
        database
            .save_contact_profile(&SaveContactRequest {
                id: Some(request.id.clone()),
                display_name: request.display_name,
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: request.addresses,
                birthday: None,
                keep_in_touch: None,
                time_zone: None,
            })
            .unwrap();
        let bob = contact(&database, "Bob", "bob@example.com");
        let group = database
            .create_contact_group("Board", &[ada.clone(), bob.clone()], &[], None, None)
            .unwrap()
            .group;
        // A member whose contact hasn't synced here is left out.
        let mut record = database.contact_group_record(&group.id).unwrap().unwrap();
        record[member_field("contact:later")] = Value::Bool(true);
        database
            .upsert_synced_contact_group(&group.id, &record)
            .unwrap();
        database
            .create_contact_group("Empty", &[], &[], None, None)
            .unwrap();
        let directory = database.list_contact_group_recipients().unwrap();
        assert_eq!(
            directory
                .iter()
                .map(|group| group.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Board", "Empty"]
        );
        assert_eq!(
            directory[0].members,
            vec![
                GroupRecipient {
                    contact_id: ada,
                    display_name: Some("Ada".into()),
                    email: "ada@home.example".into(),
                    addresses: vec!["ada@home.example".into(), "ada@work.example".into()]
                },
                GroupRecipient {
                    contact_id: bob,
                    display_name: Some("Bob".into()),
                    email: "bob@example.com".into(),
                    addresses: vec!["bob@example.com".into()]
                },
            ]
        );
        assert!(directory[1].members.is_empty());
    }

    #[test]
    fn sync_records_carry_every_stored_member_and_materialize_back() {
        let database = Database::open_memory();
        let ada = contact(&database, "Ada", "ada@example.com");
        let group = database
            .create_contact_group("Board", std::slice::from_ref(&ada), &[], None, None)
            .unwrap()
            .group;
        let record = database.contact_group_record(&group.id).unwrap().unwrap();
        assert_eq!(record["name"], "Board");
        assert_eq!(record[member_field(&ada)], true);
        assert!(record.get("updatedAt").is_none());

        // A member whose contact hasn't arrived yet is stored but not listed.
        let mut incoming = record.clone();
        incoming["name"] = Value::String("Directors".into());
        incoming[member_field("contact:later")] = Value::Bool(true);
        database
            .upsert_synced_contact_group(&group.id, &incoming)
            .unwrap();
        let synced = database.get_contact_group(&group.id).unwrap().unwrap();
        assert_eq!(
            (synced.name.as_str(), synced.member_ids.clone()),
            ("Directors", vec![ada.clone()])
        );
        assert_eq!(
            database.contact_group_record(&group.id).unwrap().unwrap()
                [member_field("contact:later")],
            true
        );

        // A record without the member drops it; a duplicate name is accepted from sync.
        database
            .create_contact_group("Family", &[], &[], None, None)
            .unwrap();
        let mut dropped = incoming.clone();
        dropped.as_object_mut().unwrap().remove(&member_field(&ada));
        dropped["name"] = Value::String("family".into());
        database
            .upsert_synced_contact_group(&group.id, &dropped)
            .unwrap();
        let synced = database.get_contact_group(&group.id).unwrap().unwrap();
        assert_eq!(synced.name, "family");
        assert!(synced.member_ids.is_empty());
    }

    #[test]
    fn group_styles_validate_round_trip_and_replicate() {
        let database = Database::open_memory();
        let ada = contact(&database, "Ada", "ada@example.com");
        let write = database
            .create_contact_group(
                "  Board  ",
                std::slice::from_ref(&ada),
                &[],
                Some("teal"),
                Some("briefcase"),
            )
            .unwrap();
        assert_eq!(write.group.name, "Board");
        assert_eq!(write.group.color.as_deref(), Some("teal"));
        assert_eq!(write.group.icon.as_deref(), Some("briefcase"));
        assert!(write.fields.contains("color") && write.fields.contains("icon"));
        let record = database
            .contact_group_record(&write.group.id)
            .unwrap()
            .unwrap();
        assert_eq!(record["color"], "teal");
        assert_eq!(record["icon"], "briefcase");
        let directory = database.list_contact_group_recipients().unwrap();
        assert_eq!(directory[0].color.as_deref(), Some("teal"));
        assert_eq!(directory[0].icon.as_deref(), Some("briefcase"));

        // Unknown ids are rejected before anything is stored; an empty id
        // is the default look, like an absent one.
        assert!(database
            .create_contact_group("Odd", &[], &[], Some("#ff0000"), None)
            .is_err());
        assert!(database
            .create_contact_group("Odd", &[], &[], None, Some("users"))
            .is_err());
        assert!(!database
            .list_contact_groups()
            .unwrap()
            .iter()
            .any(|group| group.name == "Odd"));
        let plain = database
            .create_contact_group("Plain", &[], &[], Some(""), Some(""))
            .unwrap();
        assert!(plain.group.color.is_none() && plain.group.icon.is_none());
        assert!(!plain.fields.contains("color") && !plain.fields.contains("icon"));
        let plain_record = database
            .contact_group_record(&plain.group.id)
            .unwrap()
            .unwrap();
        assert!(plain_record.get("color").is_none() && plain_record.get("icon").is_none());

        // Update names only the fields that changed; clearing a style
        // names it so the record (and peers) lose it.
        let updated = database
            .update_contact_group(&write.group.id, "Directors", Some("teal"), None)
            .unwrap();
        assert_eq!(updated.group.name, "Directors");
        assert_eq!(updated.group.color.as_deref(), Some("teal"));
        assert!(updated.group.icon.is_none());
        assert_eq!(
            updated.fields,
            BTreeSet::from(["name".to_string(), "icon".to_string()])
        );
        let record = database
            .contact_group_record(&write.group.id)
            .unwrap()
            .unwrap();
        assert_eq!(record["color"], "teal");
        assert!(record.get("icon").is_none());

        // Saving the same values changes nothing to replicate.
        let same = database
            .update_contact_group(&write.group.id, "Directors", Some("teal"), None)
            .unwrap();
        assert!(same.fields.is_empty());

        // Rename keeps the style and replicates only the name.
        let renamed = database
            .rename_contact_group(&write.group.id, "Board")
            .unwrap();
        assert_eq!(renamed.group.color.as_deref(), Some("teal"));
        assert!(renamed.group.icon.is_none());
        assert_eq!(renamed.fields, BTreeSet::from(["name".to_string()]));

        assert!(database
            .update_contact_group(&write.group.id, "Board", Some("mint"), None)
            .is_err());
        assert!(database
            .update_contact_group("missing", "Board", None, None)
            .is_err());
    }

    #[test]
    fn synced_group_styles_are_lenient_and_absent_means_unset() {
        let database = Database::open_memory();
        let group = database
            .create_contact_group("Board", &[], &[], None, None)
            .unwrap()
            .group;
        let mut record = database.contact_group_record(&group.id).unwrap().unwrap();
        // An older record has no style fields at all.
        assert!(record.get("color").is_none() && record.get("icon").is_none());
        database
            .upsert_synced_contact_group(&group.id, &record)
            .unwrap();
        let stored = database.get_contact_group(&group.id).unwrap().unwrap();
        assert!(stored.color.is_none() && stored.icon.is_none());

        // A newer build's ids, a wrong type, and an empty id all store as
        // unset rather than failing.
        record["color"] = Value::String("mint".into());
        record["icon"] = serde_json::json!(7);
        database
            .upsert_synced_contact_group(&group.id, &record)
            .unwrap();
        let stored = database.get_contact_group(&group.id).unwrap().unwrap();
        assert!(stored.color.is_none() && stored.icon.is_none());

        record["color"] = Value::String("coral".into());
        record["icon"] = Value::String("crown".into());
        database
            .upsert_synced_contact_group(&group.id, &record)
            .unwrap();
        let stored = database.get_contact_group(&group.id).unwrap().unwrap();
        assert_eq!(stored.color.as_deref(), Some("coral"));
        assert_eq!(stored.icon.as_deref(), Some("crown"));
        assert_eq!(
            database.contact_group_record(&group.id).unwrap().unwrap()["color"],
            "coral"
        );

        // A resolved record without the fields (a peer cleared them, or an
        // older build never had them) unsets the style here.
        let mut cleared = record.clone();
        cleared.as_object_mut().unwrap().remove("color");
        cleared.as_object_mut().unwrap().remove("icon");
        database
            .upsert_synced_contact_group(&group.id, &cleared)
            .unwrap();
        let stored = database.get_contact_group(&group.id).unwrap().unwrap();
        assert!(stored.color.is_none() && stored.icon.is_none());
    }
}
