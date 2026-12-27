//! Address book profiles and mail-derived contacts.

use super::DatabaseError;
use super::{Database, DbResult};
use crate::mime::NormalizedMessage;
use crate::models::{
    ContactActivity, ContactFile, ContactFiles, ContactProfile, ContactTimelineItem, KeepInTouch,
    SaveContactRequest, ScheduleEvent,
};
use chrono::Utc;
use chrono::{DateTime, Duration, NaiveDate};
use rusqlite::params;
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use uuid::Uuid;

const MAX_CONTACTS: usize = 5_000;
/// Arrivals kept for estimating how often someone writes.
const MAX_ACTIVITY_ARRIVALS: usize = 24;
pub(crate) const MAX_CONTACT_FILES: usize = 100;
/// Longest keep-in-touch interval: two years.
pub(crate) const MAX_KEEP_IN_TOUCH_DAYS: i64 = 730;
/// Furthest a keep-in-touch reminder can be snoozed: two years.
const MAX_KEEP_IN_TOUCH_SNOOZE_DAYS: i64 = 730;
/// Maximum character length of a contact phone number.
pub(crate) const MAX_PHONE_LENGTH: usize = 64;
/// Birthday, interval, keep-in-touch timestamps, timezone, and phone, read by [`contact_extras`].
const CONTACT_EXTRA_COLUMNS: &str =
    "c.birthday,c.kit_interval_days,c.kit_started_at,c.kit_snoozed_until,c.kit_snoozed_at,c.kit_last_touch_at,c.time_zone,c.phone";

pub(super) fn index_contact_message(
    tx: &rusqlite::Transaction<'_>,
    account_id: &str,
    thread_id: &str,
    message: &NormalizedMessage,
    mine: &std::collections::BTreeSet<String>,
) -> DbResult<()> {
    index_contact_addresses(
        tx,
        account_id,
        &message.id,
        thread_id,
        &message.from,
        &message.to,
        message.unsubscribe.is_some(),
        &message.date,
        mine,
    )
}

/// Index one message's contact interactions, deciding `sent` vs `received` by
/// whether the From is one of the ACCOUNT'S sending identities — not only the
/// login address (`docs/imap-design.md`, "Identities" > "Sent by me"). `mine`
/// is the normalized identity set, loaded ONCE by the caller per message/batch
/// (see [`sending_addresses_for_account`]) so this stays O(1) per message with
/// no second connection. A Gmail / single-identity account's `mine` is
/// `{account}`, so its sent/received split is unchanged.
#[allow(clippy::too_many_arguments)]
fn index_contact_addresses(
    tx: &rusqlite::Transaction<'_>,
    account_id: &str,
    message_id: &str,
    thread_id: &str,
    sender: &str,
    recipients: &[String],
    automated: bool,
    sent_at: &str,
    mine: &std::collections::BTreeSet<String>,
) -> DbResult<()> {
    // The `account_id` column still records the owning account key, lowercased
    // exactly as before — only the sent/received DECISION widened to the whole
    // identity set.
    let owner = account_id.trim().to_ascii_lowercase();
    let from = crate::correspondence::stored_addresses(sender);
    if let Some((name, email)) = from.into_iter().next() {
        let email = email.to_ascii_lowercase();
        // "Sent by me" when the From is ANY of my identities.
        if mine.contains(&email) {
            for raw in recipients {
                for (name, address) in crate::correspondence::stored_addresses(raw) {
                    let address = address.to_ascii_lowercase();
                    // Skip an empty recipient and any recipient that is one of
                    // MY OWN identities (self-addressed Bcc, or a copy to
                    // another of my addresses) — it is not an outbound contact.
                    if address.is_empty() || mine.contains(&address) {
                        continue;
                    }
                    tx.execute("INSERT OR IGNORE INTO contact_interactions(message_id,thread_id,account_id,email,display_name,direction,sent_at) VALUES(?1,?2,?3,?4,?5,'sent',?6)",params![message_id,thread_id,owner,address,(!name.is_empty()&&!name.eq_ignore_ascii_case(&address)).then_some(name),sent_at])?;
                }
            }
        } else if !email.is_empty() && !automated {
            tx.execute("INSERT OR IGNORE INTO contact_interactions(message_id,thread_id,account_id,email,display_name,direction,sent_at) VALUES(?1,?2,?3,?4,?5,'received',?6)",params![message_id,thread_id,owner,email,(!name.is_empty()&&!name.eq_ignore_ascii_case(&email)).then_some(name),sent_at])?;
        }
    }
    Ok(())
}

impl Database {
    // Only exercised by tests now that the v44 upgrade hook was removed with
    // the historical migration chain (migrate() refuses pre-baseline
    // databases). Kept because the open-path test helper and a contacts test
    // still rebuild interactions from scratch.
    #[cfg(test)]
    pub fn rebuild_contact_interactions(&self) -> DbResult<()> {
        self.with_transaction(|tx|{
            tx.execute("DELETE FROM contact_interactions",[])?;
            let mut statement=tx.prepare("SELECT m.id,m.thread_id,t.account_id,m.sender,m.recipients_json,m.unsubscribe_json,m.sent_at FROM messages m JOIN threads t ON t.id=m.thread_id")?;
            let rows=statement.query_map([],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?,row.get::<_,Option<String>>(5)?.is_some(),row.get::<_,String>(6)?)))?;
            let collected=rows.collect::<Result<Vec<_>,_>>()?;drop(statement);
            // Cache each account's identity set so a full rebuild reads the
            // identities JSON ONCE per account, not once per message.
            let mut identity_sets: std::collections::HashMap<String, std::collections::BTreeSet<String>> = std::collections::HashMap::new();
            for (message_id,thread_id,account_id,sender,recipients_json,automated,sent_at) in collected {
                let recipients=serde_json::from_str::<Vec<String>>(&recipients_json).unwrap_or_default();
                let mine = identity_sets
                    .entry(account_id.clone())
                    .or_insert_with(|| super::sending_addresses_for_account(tx, &account_id))
                    .clone();
                index_contact_addresses(tx,&account_id,&message_id,&thread_id,&sender,&recipients,automated,&sent_at,&mine)?;
            }
            Ok(())
        })
    }
    pub fn pin_contact(
        &self,
        account_id: &str,
        email: &str,
        display_name: Option<&str>,
    ) -> DbResult<()> {
        let email = email.trim().to_ascii_lowercase();
        if !email.contains('@') || email.len() > 320 {
            return Err(DatabaseError::invalid("Enter a valid email address"));
        }
        self.with_connection(|connection|{connection.execute("INSERT INTO pinned_contacts(account_id,email,display_name,pinned_at) VALUES(?1,?2,?3,?4) ON CONFLICT(account_id,email) DO UPDATE SET display_name=excluded.display_name",params![account_id,email,display_name,Utc::now().to_rfc3339()])?;Ok(())})?;
        let owner: Option<String> = self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT contact_id FROM contact_addresses WHERE email=?1",
                    [&email],
                    |row| row.get(0),
                )
                .optional()?)
        })?;
        if let Some(id) = owner {
            self.with_connection(|connection| {
                connection.execute("UPDATE contacts SET favorite=1 WHERE id=?1", [id])?;
                Ok(())
            })?;
        } else {
            let _ = self.save_contact_profile(&SaveContactRequest {
                id: None,
                display_name: display_name.map(ToOwned::to_owned),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: true,
                addresses: vec![email],
                birthday: None,
                keep_in_touch: None,
                time_zone: None,
            })?;
        }
        Ok(())
    }

    pub fn unpin_contact(&self, account_id: &str, email: &str) -> DbResult<()> {
        let normalized = email.trim().to_ascii_lowercase();
        self.with_connection(|connection|{connection.execute("DELETE FROM pinned_contacts WHERE account_id=?1 AND email=?2",params![account_id,normalized])?;let remaining:bool=connection.query_row("SELECT EXISTS(SELECT 1 FROM pinned_contacts WHERE email=?1)",[&normalized],|row|row.get(0))?;if !remaining{connection.execute("UPDATE contacts SET favorite=0 WHERE id IN (SELECT contact_id FROM contact_addresses WHERE email=?1)",[&normalized])?;}Ok(())})
    }

    /// Returns every user-saved profile, without merging derived mail
    /// suggestions or applying the interactive contact-list result limit.
    /// Export and sync repair must enumerate the persisted entity set exactly.
    pub fn list_saved_contact_profiles(&self) -> DbResult<Vec<ContactProfile>> {
        self.with_connection(|connection|{
            let mut statement=connection.prepare(
                &format!("SELECT c.id,c.display_name,c.role,c.company,c.location,c.bio,c.notes,c.links_json,c.photo_data,c.favorite,
                    COALESCE((SELECT json_group_array(email) FROM (SELECT a.email FROM contact_addresses a WHERE a.contact_id=c.id ORDER BY a.position,a.email)),'[]'),
                    COALESCE(stats.sent_count,0),COALESCE(stats.received_count,0),stats.last_interacted_at,{CONTACT_EXTRA_COLUMNS}
                 FROM contacts c
                 LEFT JOIN (
                    SELECT ca.contact_id,
                        COUNT(DISTINCT CASE WHEN ci.direction='sent' THEN ci.message_id END) AS sent_count,
                        COUNT(DISTINCT CASE WHEN ci.direction='received' THEN ci.message_id END) AS received_count,
                        MAX(ci.sent_at) AS last_interacted_at
                    FROM contact_addresses ca LEFT JOIN contact_interactions ci ON ci.email=ca.email
                    GROUP BY ca.contact_id
                 ) stats ON stats.contact_id=c.id
                 ORDER BY c.favorite DESC,c.updated_at DESC"))?;
            let rows=statement.query_map([],|row|Ok((
                row.get::<_,String>(0)?,row.get::<_,Option<String>>(1)?,row.get::<_,Option<String>>(2)?,
                row.get::<_,Option<String>>(3)?,row.get::<_,Option<String>>(4)?,row.get::<_,Option<String>>(5)?,
                row.get::<_,Option<String>>(6)?,row.get::<_,String>(7)?,row.get::<_,Option<String>>(8)?,
                row.get::<_,bool>(9)?,row.get::<_,String>(10)?,row.get::<_,i64>(11)?,row.get::<_,i64>(12)?,
                row.get::<_,Option<String>>(13)?,contact_extras(row,14)?,
            )))?;
            rows.map(|row|{
                let(id,display_name,role,company,location,bio,notes,links,photo_data,favorite,addresses,sent_count,received_count,last_interacted_at,(birthday,keep_in_touch,time_zone,phone))=row?;
                let keep_in_touch_due_at=keep_in_touch_due_at(&keep_in_touch,last_interacted_at.as_deref());
                Ok(ContactProfile{id,display_name,role,company,phone,location,bio,notes,links:serde_json::from_str(&links).unwrap_or_default(),photo_data,favorite,addresses:serde_json::from_str(&addresses).unwrap_or_default(),sent_count,received_count,last_interacted_at,birthday,keep_in_touch,keep_in_touch_due_at,time_zone})
            }).collect()
        })
    }

    pub fn list_contact_profiles(
        &self,
        query: &str,
        limit: usize,
    ) -> DbResult<Vec<ContactProfile>> {
        self.list_contact_profiles_for_account(query, limit, None)
    }

    pub fn list_contact_profiles_for_account(
        &self,
        query: &str,
        limit: usize,
        account_id: Option<&str>,
    ) -> DbResult<Vec<ContactProfile>> {
        let needle = query.trim().to_ascii_lowercase();
        let phone_needle = phone_search_digits(&needle);
        let limit = limit.clamp(1, MAX_CONTACTS);
        let saved = self.with_connection(|connection| {
            // A saved profile is shared across accounts. In a scoped view it
            // appears where it has mail history; profiles with no history stay
            // available everywhere. Filter before LIMIT to avoid hiding rows.
            let mut statement = connection.prepare(&format!(
                "SELECT c.id,c.display_name,c.role,c.company,c.location,c.bio,c.notes,c.links_json,
                        c.photo_data,c.favorite,{CONTACT_EXTRA_COLUMNS}
                 FROM contacts c
                 WHERE (?3 IS NULL
                   OR EXISTS(SELECT 1 FROM contact_addresses a JOIN contact_interactions ci ON ci.email=a.email WHERE a.contact_id=c.id AND ci.account_id=?3)
                   OR NOT EXISTS(SELECT 1 FROM contact_addresses a JOIN contact_interactions ci ON ci.email=a.email WHERE a.contact_id=c.id))
                   AND (?2=''
                     OR lower(coalesce(c.display_name,'') || ' ' || coalesce(c.role,'') || ' ' || coalesce(c.company,'') || ' ' || coalesce(c.phone,'') || ' ' || coalesce(c.location,'') || ' ' || coalesce(c.bio,'') || ' ' || coalesce(c.notes,'') || ' ' || coalesce(c.links_json,'') || ' ' || coalesce((SELECT group_concat(email,' ') FROM contact_addresses a WHERE a.contact_id=c.id),'')) LIKE '%' || ?2 || '%'
                     OR (?4 <> '' AND replace(replace(replace(replace(replace(replace(coalesce(c.phone,''),' ',''),'-',''),'(',''),')',''),'.',''),'+','') LIKE '%' || ?4 || '%'))
                 ORDER BY c.favorite DESC,c.updated_at DESC LIMIT ?1"))?;
            let rows = statement.query_map(params![limit as i64,needle,account_id,phone_needle], |row| {
                Ok((row.get::<_,String>(0)?,row.get::<_,Option<String>>(1)?,row.get::<_,Option<String>>(2)?,
                    row.get::<_,Option<String>>(3)?,row.get::<_,Option<String>>(4)?,row.get::<_,Option<String>>(5)?,
                    row.get::<_,Option<String>>(6)?,row.get::<_,String>(7)?,row.get::<_,Option<String>>(8)?,
                    row.get::<_,bool>(9)?,contact_extras(row,10)?))
            })?;
            rows.collect::<Result<Vec<_>,_>>().map_err(Into::into)
        })?;
        let mut mail_history = Vec::new();
        for account in self
            .list_accounts()?
            .into_iter()
            .filter(|account| account_id.is_none_or(|selected| selected == account.email))
        {
            mail_history.extend(self.contact_suggestions_including_suppressed(
                &account.email,
                "",
                MAX_CONTACTS,
            )?);
        }
        let mut stats = HashMap::<String, (i64, i64, Option<String>)>::new();
        for item in &mail_history {
            let entry = stats
                .entry(item.email.to_ascii_lowercase())
                .or_insert((0, 0, None));
            entry.0 += item.sent_count;
            entry.1 += item.received_count;
            if entry
                .2
                .as_deref()
                .is_none_or(|last| item.last_interacted_at.as_str() > last)
            {
                entry.2 = Some(item.last_interacted_at.clone());
            }
        }
        let mut profiles = Vec::new();
        for (
            id,
            name,
            role,
            company,
            location,
            bio,
            notes,
            links,
            photo,
            favorite,
            (birthday, keep_in_touch, time_zone, phone),
        ) in saved
        {
            let addresses = self.contact_addresses(&id)?;
            let query_text = format!(
                "{} {} {} {} {} {} {} {} {}",
                name.as_deref().unwrap_or(""),
                role.as_deref().unwrap_or(""),
                company.as_deref().unwrap_or(""),
                phone.as_deref().unwrap_or(""),
                location.as_deref().unwrap_or(""),
                bio.as_deref().unwrap_or(""),
                notes.as_deref().unwrap_or(""),
                links,
                addresses.join(" ")
            )
            .to_ascii_lowercase();
            let phone_matches = !phone_needle.is_empty()
                && phone
                    .as_deref()
                    .is_some_and(|value| strip_phone_punctuation(value).contains(&phone_needle));
            if !needle.is_empty() && !query_text.contains(&needle) && !phone_matches {
                continue;
            }
            let mut sent = 0;
            let mut received = 0;
            let mut last = None::<String>;
            for email in &addresses {
                if let Some((s, r, date)) = stats.get(&email.to_ascii_lowercase()) {
                    sent += s;
                    received += r;
                    if date
                        .as_deref()
                        .is_some_and(|value| last.as_deref().is_none_or(|old| value > old))
                    {
                        last = date.clone();
                    }
                }
            }
            // A scoped view counts only this account's mail, but a reminder
            // is satisfied by mail from any account.
            let keep_in_touch_due_at = if keep_in_touch.interval_days.is_some() {
                let (_, _, latest) = self.contact_interaction_summary(&addresses)?;
                keep_in_touch_due_at(&keep_in_touch, latest.as_deref())
            } else {
                None
            };
            profiles.push(ContactProfile {
                id,
                display_name: name,
                role,
                company,
                phone,
                location,
                bio,
                notes,
                links: serde_json::from_str(&links).unwrap_or_default(),
                photo_data: photo,
                favorite,
                addresses,
                sent_count: sent,
                received_count: received,
                last_interacted_at: last,
                birthday,
                keep_in_touch,
                keep_in_touch_due_at,
                time_zone,
            });
        }
        // The existing ranked suggestion query supplies mail-derived entries and
        // intentionally retains per-account ranking behavior for compose.
        let mut derived = HashMap::<String, ContactProfile>::new();
        for item in mail_history {
            if item.sent_count == 0 {
                continue;
            }
            let email = item.email.to_ascii_lowercase();
            if profiles.iter().any(|profile| {
                profile
                    .addresses
                    .iter()
                    .any(|address| address.eq_ignore_ascii_case(&email))
            }) {
                continue;
            }
            let profile = derived.entry(email.clone()).or_insert(ContactProfile {
                id: format!("derived:{email}"),
                display_name: item.display_name.clone(),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: item.pinned,
                addresses: vec![email],
                sent_count: 0,
                received_count: 0,
                last_interacted_at: None,
                birthday: None,
                keep_in_touch: KeepInTouch::default(),
                keep_in_touch_due_at: None,
                time_zone: None,
            });
            profile.sent_count += item.sent_count;
            profile.received_count += item.received_count;
            if profile.display_name.is_none() {
                profile.display_name = item.display_name;
            }
            if profile
                .last_interacted_at
                .as_deref()
                .is_none_or(|last| item.last_interacted_at.as_str() > last)
            {
                profile.last_interacted_at = Some(item.last_interacted_at);
            }
            profile.favorite |= item.pinned;
        }
        // People from cached meetings join the same derived entries: a
        // meeting-only person gets a profile with no mail counts, and a
        // person with both keeps one profile whose last interaction is
        // whichever came later (a meeting that already started counts;
        // a future one does not set it). Meeting people are device-local
        // like saved profiles, so they appear in every account view.
        for (email, person) in self.meeting_contact_people()? {
            if profiles.iter().any(|profile| {
                profile
                    .addresses
                    .iter()
                    .any(|address| address.eq_ignore_ascii_case(&email))
            }) {
                continue;
            }
            let entry = derived.entry(email.clone()).or_insert(ContactProfile {
                id: format!("derived:{email}"),
                display_name: person.display_name.clone(),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: vec![email.clone()],
                sent_count: 0,
                received_count: 0,
                last_interacted_at: person.last_started_at.clone(),
                birthday: None,
                keep_in_touch: KeepInTouch::default(),
                keep_in_touch_due_at: None,
                time_zone: None,
            });
            if entry.display_name.is_none() {
                entry.display_name = person.display_name;
            }
            if let Some(started) = person.last_started_at {
                if entry
                    .last_interacted_at
                    .as_deref()
                    .is_none_or(|last| started.as_str() > last)
                {
                    entry.last_interacted_at = Some(started);
                }
            }
        }
        profiles.extend(derived.into_values().filter(|profile| {
            needle.is_empty()
                || profile
                    .display_name
                    .as_deref()
                    .is_some_and(|name| name.to_ascii_lowercase().contains(&needle))
                || profile.addresses[0].contains(&needle)
        }));
        let system = self.system_contact_profiles_for_account(query, account_id)?;
        let system_addresses: std::collections::HashSet<_> = system
            .iter()
            .flat_map(|p| p.addresses.iter().cloned())
            .collect();
        profiles.retain(|p| {
            !p.id.starts_with("derived:")
                || !p.addresses.iter().any(|a| system_addresses.contains(a))
        });
        profiles.extend(system);
        profiles.sort_by(|a, b| {
            b.favorite
                .cmp(&a.favorite)
                .then_with(|| b.last_interacted_at.cmp(&a.last_interacted_at))
                .then_with(|| a.display_name.cmp(&b.display_name))
        });
        profiles.truncate(limit);
        Ok(profiles)
    }

    pub fn get_contact_profile(&self, id: &str) -> DbResult<Option<ContactProfile>> {
        if id.starts_with("derived:mac:") {
            return Ok(self
                .system_contact_profiles("")?
                .into_iter()
                .find(|p| p.id == id));
        }
        if let Some(email) = id.strip_prefix("derived:") {
            let mut suggestions = Vec::new();
            for account in self.list_accounts()? {
                suggestions.extend(self.contact_suggestions_including_suppressed(
                    &account.email,
                    email,
                    MAX_CONTACTS,
                )?);
            }
            let matching = suggestions
                .into_iter()
                .filter(|item| item.email.eq_ignore_ascii_case(email) && item.sent_count > 0)
                .collect::<Vec<_>>();
            let meeting = self
                .meeting_contact_people()?
                .remove(&email.to_ascii_lowercase());
            if matching.is_empty() && meeting.is_none() {
                return Ok(None);
            }
            let (sent, received, mail_last) =
                self.contact_interaction_summary(&[email.to_string()])?;
            let meeting_last = meeting
                .as_ref()
                .and_then(|person| person.last_started_at.clone());
            let last = [mail_last, meeting_last].into_iter().flatten().max();
            return Ok(Some(ContactProfile {
                id: id.to_string(),
                display_name: matching
                    .iter()
                    .find_map(|item| item.display_name.clone())
                    .or_else(|| meeting.as_ref().and_then(|p| p.display_name.clone())),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: matching.iter().any(|item| item.pinned),
                addresses: vec![email.to_string()],
                sent_count: sent,
                received_count: received,
                last_interacted_at: last,
                birthday: None,
                keep_in_touch: KeepInTouch::default(),
                keep_in_touch_due_at: None,
                time_zone: None,
            }));
        }
        self.with_connection(|connection| {
            let row = connection.query_row(
                &format!("SELECT c.id,c.display_name,c.role,c.company,c.location,c.bio,c.notes,c.links_json,c.photo_data,c.favorite,{CONTACT_EXTRA_COLUMNS} FROM contacts c WHERE c.id=?1"),[id],|row|Ok((row.get::<_,String>(0)?,row.get::<_,Option<String>>(1)?,row.get::<_,Option<String>>(2)?,row.get::<_,Option<String>>(3)?,row.get::<_,Option<String>>(4)?,row.get::<_,Option<String>>(5)?,row.get::<_,Option<String>>(6)?,row.get::<_,String>(7)?,row.get::<_,Option<String>>(8)?,row.get::<_,bool>(9)?,contact_extras(row,10)?))).optional()?;
            Ok(row)
        })?.map(|(id,display_name,role,company,location,bio,notes,links,photo_data,favorite,(birthday,keep_in_touch,time_zone,phone))| {
            let addresses=self.contact_addresses(&id)?;
            let (sent_count,received_count,last_interacted_at)=self.contact_interaction_summary(&addresses)?;
            let keep_in_touch_due_at=keep_in_touch_due_at(&keep_in_touch,last_interacted_at.as_deref());
            Ok(ContactProfile{id,display_name,role,company,phone,location,bio,notes,links:serde_json::from_str(&links).unwrap_or_default(),photo_data,favorite,addresses,sent_count,received_count,last_interacted_at,birthday,keep_in_touch,keep_in_touch_due_at,time_zone})
        }).transpose()
    }

    /// The timezone remembered for a saved contact with this address, if any.
    pub fn contact_time_zone(&self, email: &str) -> DbResult<Option<String>> {
        let email = email.trim().to_ascii_lowercase();
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT c.time_zone FROM contacts c JOIN contact_addresses a ON a.contact_id=c.id WHERE a.email=?1",
                    [&email],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten())
        })
    }

    /// Remembers (or, with `None`, forgets) the timezone a sender's proposed
    /// times are in. Setting a zone for someone with no saved contact saves
    /// one, since the zone has to live somewhere; clearing it for such a
    /// person does nothing. Returns the contact that changed.
    pub fn set_contact_time_zone(
        &self,
        email: &str,
        display_name: Option<&str>,
        time_zone: Option<&str>,
    ) -> DbResult<Option<ContactProfile>> {
        let email = email.trim().to_ascii_lowercase();
        if !email.contains('@') || email.len() > 320 || email.chars().any(char::is_whitespace) {
            return Err(DatabaseError::invalid("Enter a valid email address"));
        }
        let zone = time_zone.map(validate_time_zone).transpose()?;
        let owner: Option<String> = self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT contact_id FROM contact_addresses WHERE email=?1",
                    [&email],
                    |row| row.get(0),
                )
                .optional()?)
        })?;
        let Some(id) = owner else {
            if zone.is_none() {
                return Ok(None);
            }
            return self
                .save_contact_profile(&SaveContactRequest {
                    id: None,
                    display_name: display_name
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(|name| name.chars().take(200).collect()),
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
                    time_zone: Some(zone),
                })
                .map(Some);
        };
        self.with_connection(|connection| {
            connection.execute(
                "UPDATE contacts SET time_zone=?1,updated_at=?2 WHERE id=?3",
                params![zone, Utc::now().to_rfc3339(), id],
            )?;
            Ok(())
        })?;
        self.get_contact_profile(&id)
    }

    pub fn save_contact_profile(&self, request: &SaveContactRequest) -> DbResult<ContactProfile> {
        let id = self.with_transaction(|tx| save_contact_on(tx, request))?;
        self.get_contact_profile(&id)?
            .ok_or(DatabaseError::NotFound("Saved contact"))
    }

    /// Saved contacts with keep-in-touch reminders or a birthday, soonest
    /// reminder first. Contacts without a reminder follow, by name.
    pub fn list_keep_in_touch(&self) -> DbResult<Vec<ContactProfile>> {
        let mut profiles = self
            .list_saved_contact_profiles()?
            .into_iter()
            .filter(|profile| {
                profile.keep_in_touch.interval_days.is_some() || profile.birthday.is_some()
            })
            .collect::<Vec<_>>();
        profiles.sort_by(|a, b| {
            let due = |profile: &ContactProfile| {
                profile
                    .keep_in_touch_due_at
                    .as_deref()
                    .and_then(parse_instant)
            };
            match (due(a), due(b)) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
            .then_with(|| a.display_name.cmp(&b.display_name))
        });
        Ok(profiles)
    }

    /// Turns reminders on (or changes the interval) for every contact in
    /// `ids`, or off when `interval_days` is `None`. Mail-derived contacts
    /// are saved first, so the returned profiles carry their saved ids.
    pub fn set_keep_in_touch(
        &self,
        ids: &[String],
        interval_days: Option<i64>,
    ) -> DbResult<Vec<ContactProfile>> {
        if ids.is_empty() || ids.len() > MAX_CONTACTS {
            return Err(DatabaseError::invalid(format!(
                "Choose between 1 and {MAX_CONTACTS} contacts"
            )));
        }
        if let Some(days) = interval_days {
            validate_keep_in_touch_days(days)?;
        }
        let mut saved_ids = Vec::with_capacity(ids.len());
        for id in ids {
            let saved = self.ensure_saved_contact(id)?;
            if !saved_ids.contains(&saved) {
                saved_ids.push(saved);
            }
        }
        let now = Utc::now().to_rfc3339();
        self.with_transaction(|tx| {
            for id in &saved_ids {
                // SQLite evaluates every SET expression against the old row,
                // so `kit_interval_days IS NULL` means "was off until now".
                // Changing an interval keeps the original start; turning
                // reminders off also drops a pending snooze.
                tx.execute(
                    "UPDATE contacts SET
                        kit_started_at=CASE WHEN ?1 IS NULL THEN NULL WHEN kit_interval_days IS NULL THEN ?2 ELSE COALESCE(kit_started_at,?2) END,
                        kit_snoozed_until=CASE WHEN ?1 IS NULL THEN NULL ELSE kit_snoozed_until END,
                        kit_snoozed_at=CASE WHEN ?1 IS NULL THEN NULL ELSE kit_snoozed_at END,
                        kit_interval_days=?1,
                        updated_at=?2
                     WHERE id=?3",
                    params![interval_days, now, id],
                )?;
            }
            Ok(())
        })?;
        saved_ids
            .iter()
            .map(|id| {
                self.get_contact_profile(id)?
                    .ok_or(DatabaseError::NotFound("Saved contact"))
            })
            .collect()
    }

    /// Pushes the next reminder to `until`, or clears the snooze. A touch
    /// after the snooze was set supersedes it (see [`keep_in_touch_due_at`]).
    pub fn snooze_keep_in_touch(&self, id: &str, until: Option<&str>) -> DbResult<ContactProfile> {
        let now = Utc::now();
        let until = match until {
            Some(value) => {
                let instant = parse_instant(value)
                    .ok_or_else(|| DatabaseError::invalid("Choose a valid snooze date"))?;
                if instant <= now || instant > now + Duration::days(MAX_KEEP_IN_TOUCH_SNOOZE_DAYS) {
                    return Err(DatabaseError::invalid(
                        "Choose a snooze date within the next two years",
                    ));
                }
                Some(instant.to_rfc3339())
            }
            None => None,
        };
        let changed = self.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE contacts SET kit_snoozed_until=?1,kit_snoozed_at=CASE WHEN ?1 IS NULL THEN NULL ELSE ?2 END,updated_at=?2 WHERE id=?3 AND kit_interval_days IS NOT NULL",
                params![until, now.to_rfc3339(), id],
            )?)
        })?;
        if changed == 0 {
            return Err(DatabaseError::invalid(
                "Turn on keep in touch for this contact before snoozing",
            ));
        }
        self.get_contact_profile(id)?
            .ok_or(DatabaseError::NotFound("Saved contact"))
    }

    /// Logs a touch outside email (a call, a coffee) at the current time,
    /// which also ends any snooze.
    pub fn mark_contacted(&self, id: &str) -> DbResult<ContactProfile> {
        let id = self.ensure_saved_contact(id)?;
        let now = Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            connection.execute(
                "UPDATE contacts SET kit_last_touch_at=?1,kit_snoozed_until=NULL,kit_snoozed_at=NULL,updated_at=?1 WHERE id=?2",
                params![now, id],
            )?;
            Ok(())
        })?;
        self.get_contact_profile(&id)?
            .ok_or(DatabaseError::NotFound("Saved contact"))
    }

    /// Returns a saved contact id, saving a `derived:<email>` contact first.
    pub(super) fn ensure_saved_contact(&self, id: &str) -> DbResult<String> {
        let profile = self
            .get_contact_profile(id)?
            .ok_or(DatabaseError::NotFound("Contact"))?;
        if !profile.id.starts_with("derived:") {
            return Ok(profile.id);
        }
        let saved = self.save_contact_profile(&SaveContactRequest {
            id: Some(profile.id),
            display_name: profile.display_name,
            role: profile.role,
            company: profile.company,
            phone: profile.phone,
            location: None,
            bio: None,
            notes: None,
            links: Vec::new(),
            photo_data: None,
            favorite: profile.favorite,
            addresses: profile.addresses,
            birthday: None,
            keep_in_touch: None,
            time_zone: None,
        })?;
        Ok(saved.id)
    }

    pub fn delete_contact_profile(&self, id: &str) -> DbResult<()> {
        self.with_transaction(|tx| {
            let mut statement =
                tx.prepare("SELECT email FROM contact_addresses WHERE contact_id=?1")?;
            let rows = statement.query_map([id], |row| row.get::<_, String>(0))?;
            let addresses = rows.collect::<Result<Vec<_>, _>>()?;
            drop(statement);
            tx.execute("DELETE FROM contacts WHERE id=?1", [id])?;
            tx.execute(
                "DELETE FROM contact_group_members WHERE contact_id=?1",
                [id],
            )?;
            for email in addresses {
                tx.execute("DELETE FROM pinned_contacts WHERE email=?1", [email])?;
            }
            Ok(())
        })
    }

    #[cfg(test)]
    pub fn contact_timeline(
        &self,
        id: &str,
        offset: usize,
        limit: usize,
    ) -> DbResult<Vec<ContactTimelineItem>> {
        self.contact_timeline_for_account(id, offset, limit, None)
    }

    pub fn contact_timeline_for_account(
        &self,
        id: &str,
        offset: usize,
        limit: usize,
        account_id: Option<&str>,
    ) -> DbResult<Vec<ContactTimelineItem>> {
        let addresses = self.contact_address_list(id)?;
        if addresses.is_empty() {
            return Ok(Vec::new());
        }
        let marks = std::iter::repeat_n("?", addresses.len())
            .collect::<Vec<_>>()
            .join(",");
        let mut values = addresses
            .iter()
            .map(|email| rusqlite::types::Value::Text(email.to_ascii_lowercase()))
            .collect::<Vec<_>>();
        for _ in 0..2 {
            values.push(
                account_id
                    .map(|id| rusqlite::types::Value::Text(id.to_string()))
                    .unwrap_or(rusqlite::types::Value::Null),
            );
        }
        self.interaction_threads(
            &format!("ci.email IN ({marks}) AND (? IS NULL OR ci.account_id=?)"),
            values,
            offset,
            limit.min(100),
        )
    }

    /// Like [`Self::contact_timeline_for_account`], but scoped to an explicit
    /// set of accounts: only interactions whose account is in `account_ids`
    /// match. The account filter runs in SQL before `LIMIT`/`OFFSET`, so
    /// pagination is exact and accounts outside the set never leak into a
    /// page. An empty set matches nothing.
    pub fn contact_timeline_for_accounts(
        &self,
        id: &str,
        offset: usize,
        limit: usize,
        account_ids: &[String],
    ) -> DbResult<Vec<ContactTimelineItem>> {
        if account_ids.is_empty() {
            return Ok(Vec::new());
        }
        let addresses = self.contact_address_list(id)?;
        if addresses.is_empty() {
            return Ok(Vec::new());
        }
        let marks = std::iter::repeat_n("?", addresses.len())
            .collect::<Vec<_>>()
            .join(",");
        let account_marks = std::iter::repeat_n("?", account_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let mut values = addresses
            .iter()
            .map(|email| rusqlite::types::Value::Text(email.to_ascii_lowercase()))
            .collect::<Vec<_>>();
        values.extend(
            account_ids
                .iter()
                .map(|account| rusqlite::types::Value::Text(account.clone())),
        );
        self.interaction_threads(
            &format!("ci.email IN ({marks}) AND ci.account_id IN ({account_marks})"),
            values,
            offset,
            limit,
        )
    }

    /// History follows the group's current members, across every saved address.
    /// Match before paging so conversations with several members appear once.
    pub fn contact_group_timeline(
        &self,
        id: &str,
        offset: usize,
        limit: usize,
        account_id: Option<&str>,
    ) -> DbResult<Vec<ContactTimelineItem>> {
        let account = account_id
            .map(|id| rusqlite::types::Value::Text(id.to_string()))
            .unwrap_or(rusqlite::types::Value::Null);
        self.interaction_threads(
            "EXISTS (SELECT 1 FROM contact_group_members gm JOIN contact_addresses ca ON ca.contact_id=gm.contact_id WHERE gm.group_id=? AND ca.email=ci.email) AND (? IS NULL OR ci.account_id=?)",
            vec![rusqlite::types::Value::Text(id.to_string()), account.clone(), account],
            offset,
            limit.min(100),
        )
    }

    /// One row per conversation whose interactions match `filter`, newest
    /// matching interaction first.
    fn interaction_threads(
        &self,
        filter: &str,
        mut values: Vec<rusqlite::types::Value>,
        offset: usize,
        limit: usize,
    ) -> DbResult<Vec<ContactTimelineItem>> {
        self.with_connection(|connection|{
            let sql=format!("WITH matched AS (SELECT ci.thread_id,ci.account_id,ci.email,ci.sent_at,ROW_NUMBER() OVER (PARTITION BY ci.thread_id ORDER BY ci.sent_at DESC,ci.message_id DESC,ci.email) AS position FROM contact_interactions ci WHERE {filter}) SELECT t.id,t.account_id,matched.email,t.subject,t.snippet,matched.sent_at,t.labels_json FROM matched JOIN threads t ON t.id=matched.thread_id WHERE matched.position=1 ORDER BY matched.sent_at DESC,matched.thread_id LIMIT ? OFFSET ?");
            // One past the MCP page maximum (100) so a caller asking for a
            // full page plus a `hasMore` probe still gets its extra row.
            values.push(rusqlite::types::Value::Integer(limit.clamp(1,101) as i64));
            values.push(rusqlite::types::Value::Integer(offset.min(i64::MAX as usize) as i64));
            let mut statement=connection.prepare(&sql)?;
            let rows=statement.query_map(rusqlite::params_from_iter(values),|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?,row.get::<_,String>(5)?,row.get::<_,String>(6)?)))?;
            rows.map(|row|{let(thread_id,account_id,contact_email,subject,snippet,sent_at,labels)=row?;Ok(ContactTimelineItem{thread_id,account_id,contact_email,subject,snippet,sent_at,labels:serde_json::from_str(&labels).unwrap_or_default()})}).collect()
        })
    }

    /// Counts, first contact, the user's latest message, and recent arrival
    /// times for a saved contact id or a `derived:<email>` id.
    pub fn contact_activity(&self, id: &str) -> DbResult<ContactActivity> {
        let addresses = self.contact_address_list(id)?;
        let empty = ContactActivity {
            sent_count: 0,
            received_count: 0,
            thread_count: 0,
            first_at: None,
            last_sent_at: None,
            recent_received_at: Vec::new(),
        };
        if addresses.is_empty() {
            return Ok(empty);
        }
        self.with_connection(|connection|{
            let marks=std::iter::repeat_n("?", addresses.len()).collect::<Vec<_>>().join(",");
            let values=addresses.iter().map(|email|rusqlite::types::Value::Text(email.to_ascii_lowercase())).collect::<Vec<_>>();
            let (sent_count,received_count,thread_count,first_at,last_sent_at)=connection.query_row(
                &format!("SELECT COUNT(DISTINCT CASE WHEN direction='sent' THEN message_id END),COUNT(DISTINCT CASE WHEN direction='received' THEN message_id END),COUNT(DISTINCT thread_id),MIN(sent_at),MAX(CASE WHEN direction='sent' THEN sent_at END) FROM contact_interactions WHERE email IN ({marks})"),
                rusqlite::params_from_iter(values.iter()),
                |row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
            )?;
            let mut statement=connection.prepare(&format!("SELECT MAX(sent_at) AS at FROM contact_interactions WHERE direction='received' AND email IN ({marks}) GROUP BY message_id ORDER BY at DESC LIMIT {MAX_ACTIVITY_ARRIVALS}"))?;
            let recent_received_at=statement.query_map(rusqlite::params_from_iter(values.iter()),|row|row.get(0))?.collect::<Result<Vec<String>,_>>()?;
            Ok(ContactActivity{sent_count,received_count,thread_count,first_at,last_sent_at,recent_received_at})
        })
    }

    /// Non-inline attachments on messages the person sent, newest first.
    /// Calendar invitations are left out; the meetings section covers them.
    /// One file (same name, ignoring case, and size) is listed once, from its
    /// newest message: a message delivered to several of the user's accounts
    /// is stored once per account, and people re-send the same file.
    pub fn contact_files(&self, id: &str, limit: usize) -> DbResult<ContactFiles> {
        let addresses = self.contact_address_list(id)?;
        if addresses.is_empty() {
            return Ok(ContactFiles {
                files: Vec::new(),
                total: 0,
            });
        }
        self.with_connection(|connection|{
            let marks=std::iter::repeat_n("?", addresses.len()).collect::<Vec<_>>().join(",");
            let values=addresses.iter().map(|email|rusqlite::types::Value::Text(email.to_ascii_lowercase())).collect::<Vec<_>>();
            let from=format!("FROM (SELECT DISTINCT message_id FROM contact_interactions WHERE direction='received' AND email IN ({marks})) sent JOIN messages m ON m.id=sent.message_id JOIN threads t ON t.id=m.thread_id, json_each(m.attachments_json) a WHERE COALESCE(json_extract(a.value,'$.inline'),0)=0 AND trim(lower(COALESCE(json_extract(a.value,'$.mimeType'),''))) NOT LIKE 'text/calendar%' AND lower(COALESCE(json_extract(a.value,'$.filename'),'')) NOT LIKE '%.ics'");
            let distinct=format!("FROM (SELECT m.id AS message_id,m.thread_id,t.subject,m.sent_at,a.key AS part,a.value AS attachment,ROW_NUMBER() OVER (PARTITION BY lower(trim(COALESCE(json_extract(a.value,'$.filename'),''))),COALESCE(json_extract(a.value,'$.size'),-1) ORDER BY m.sent_at DESC,m.id,a.key) AS copy {from}) WHERE copy=1");
            let total=connection.query_row(&format!("SELECT COUNT(*) {distinct}"),rusqlite::params_from_iter(values.iter()),|row|row.get(0))?;
            let mut statement=connection.prepare(&format!("SELECT message_id,thread_id,subject,sent_at,attachment {distinct} ORDER BY sent_at DESC,message_id,part LIMIT {}",limit.clamp(1,MAX_CONTACT_FILES)))?;
            let rows=statement.query_map(rusqlite::params_from_iter(values.iter()),|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?)))?;
            let mut files=Vec::new();
            for row in rows {
                let (message_id,thread_id,subject,sent_at,attachment)=row?;
                // A malformed stored attachment is skipped rather than failing the list.
                if let Ok(attachment)=serde_json::from_str(&attachment) {
                    files.push(ContactFile{message_id,thread_id,subject,sent_at,attachment});
                }
            }
            Ok(ContactFiles{files,total})
        })
    }

    /// Maps each address that belongs to a saved contact to that contact's id.
    /// Addresses without a saved owner are omitted.
    pub fn contact_ids_for_addresses(
        &self,
        emails: &[String],
    ) -> DbResult<std::collections::HashMap<String, String>> {
        self.with_connection(|connection| {
            let mut statement =
                connection.prepare("SELECT contact_id FROM contact_addresses WHERE email=?1")?;
            let mut owners = std::collections::HashMap::new();
            for raw in emails {
                let email = raw.trim().to_ascii_lowercase();
                if email.is_empty() || owners.contains_key(&email) {
                    continue;
                }
                let owner: Option<String> =
                    statement.query_row([&email], |row| row.get(0)).optional()?;
                if let Some(owner) = owner {
                    owners.insert(email, owner);
                }
            }
            Ok(owners)
        })
    }

    /// Maps each address that belongs to a saved or system (Mac) contact to
    /// that contact's display name. A saved contact wins over a system one;
    /// addresses with no named owner are omitted.
    pub fn contact_names_for_addresses(
        &self,
        emails: &[String],
    ) -> DbResult<std::collections::HashMap<String, String>> {
        self.with_connection(|connection| {
            let mut saved = connection.prepare(
                "SELECT c.display_name FROM contact_addresses a JOIN contacts c ON c.id=a.contact_id WHERE a.email=?1",
            )?;
            let mut system = connection.prepare(
                "SELECT display_name FROM system_contact_addresses WHERE lower(email)=?1 AND display_name IS NOT NULL",
            )?;
            let mut names = std::collections::HashMap::new();
            for raw in emails {
                let email = raw.trim().to_ascii_lowercase();
                if email.is_empty() || names.contains_key(&email) {
                    continue;
                }
                let usable = |name: Option<Option<String>>| {
                    name.flatten().filter(|name| !name.trim().is_empty())
                };
                let name = match usable(saved.query_row([&email], |row| row.get(0)).optional()?) {
                    Some(name) => Some(name),
                    None => usable(system.query_row([&email], |row| row.get(0)).optional()?),
                };
                if let Some(name) = name {
                    names.insert(email, name.trim().to_string());
                }
            }
            Ok(names)
        })
    }

    /// Resolves a saved contact id or a `derived:<email>` id to its addresses.
    pub(crate) fn contact_address_list(&self, id: &str) -> DbResult<Vec<String>> {
        if id.starts_with("derived:mac:") {
            return Ok(self
                .get_contact_profile(id)?
                .map(|p| p.addresses)
                .unwrap_or_default());
        }
        if let Some(email) = id.strip_prefix("derived:") {
            return Ok(vec![email.to_string()]);
        }
        self.contact_addresses(id)
    }

    fn contact_addresses(&self, id: &str) -> DbResult<Vec<String>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT email FROM contact_addresses WHERE contact_id=?1 ORDER BY position, email",
            )?;
            let rows = statement.query_map([id], |row| row.get(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    fn contact_interaction_summary(
        &self,
        addresses: &[String],
    ) -> DbResult<(i64, i64, Option<String>)> {
        if addresses.is_empty() {
            return Ok((0, 0, None));
        }
        self.with_connection(|connection|{
            let marks=std::iter::repeat_n("?", addresses.len()).collect::<Vec<_>>().join(",");
            let sql=format!("SELECT COUNT(DISTINCT CASE WHEN direction='sent' THEN message_id END),COUNT(DISTINCT CASE WHEN direction='received' THEN message_id END),MAX(sent_at) FROM contact_interactions WHERE email IN ({marks})");
            let values=addresses.iter().map(|email|rusqlite::types::Value::Text(email.to_ascii_lowercase())).collect::<Vec<_>>();
            connection.query_row(&sql,rusqlite::params_from_iter(values),|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).map_err(Into::into)
        })
    }

    /// People on cached events of connected calendar accounts, read at
    /// query time. Own addresses, declined events, and Google resource or
    /// group addresses are left out; a malformed cached body is skipped.
    pub(crate) fn meeting_contact_people(
        &self,
    ) -> DbResult<std::collections::BTreeMap<String, MeetingPerson>> {
        let own = self.meeting_own_addresses()?;
        let bodies = self.with_read_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT body FROM note_event_cache WHERE EXISTS(SELECT 1 FROM calendar_accounts WHERE email=account AND status='connected')",
            )?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })?;
        let now = Utc::now();
        let mut people: std::collections::BTreeMap<String, (Option<DateTime<Utc>>, MeetingPerson)> =
            std::collections::BTreeMap::new();
        for body in &bodies {
            let Ok(event) = serde_json::from_str::<ScheduleEvent>(body) else {
                continue;
            };
            if event
                .response_status
                .as_deref()
                .is_some_and(|status| status.eq_ignore_ascii_case("declined"))
            {
                continue;
            }
            let start = meeting_start(&event.start);
            let names: HashMap<String, String> = event
                .attendee_names
                .iter()
                .map(|(email, name)| {
                    (
                        crate::note_entities::normalize_contact_address(email),
                        name.clone(),
                    )
                })
                .collect();
            for raw in &event.attendees {
                let email = crate::note_entities::normalize_contact_address(raw);
                if !email.contains('@')
                    || own.contains(&email)
                    || is_resource_or_group_address(&email)
                {
                    continue;
                }
                let name = names
                    .get(&email)
                    .map(|name| name.trim())
                    .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case(&email))
                    .map(str::to_string);
                let entry = people
                    .entry(email.clone())
                    .or_insert((None, MeetingPerson::default()));
                let newer = match (entry.0, start) {
                    (None, Some(_)) => true,
                    (Some(current), Some(incoming)) => incoming > current,
                    _ => false,
                };
                if newer {
                    entry.0 = start;
                }
                if name.is_some() && (newer || entry.1.display_name.is_none()) {
                    entry.1.display_name = name;
                }
                if let Some(started) = start {
                    if started <= now {
                        let rendered = started.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                        if entry
                            .1
                            .last_started_at
                            .as_deref()
                            .is_none_or(|last| rendered.as_str() > last)
                        {
                            entry.1.last_started_at = Some(rendered);
                        }
                    }
                }
            }
        }
        Ok(people
            .into_iter()
            .map(|(email, (_, person))| (email, person))
            .collect())
    }
}

/// One person known from cached calendar events: the name their calendar
/// reports (from the most recent meeting that names them) and when their
/// most recent already-started meeting began, if any.
#[derive(Debug, Clone, Default)]
pub(crate) struct MeetingPerson {
    pub(crate) display_name: Option<String>,
    pub(crate) last_started_at: Option<String>,
}

fn meeting_start(value: &str) -> Option<DateTime<Utc>> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(value) {
        return Some(parsed.with_timezone(&Utc));
    }
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    date.and_hms_opt(0, 0, 0).map(|naive| naive.and_utc())
}

fn is_resource_or_group_address(email: &str) -> bool {
    email.ends_with("@resource.calendar.google.com")
        || email.ends_with("@group.calendar.google.com")
}

fn clean_contact_text(value: Option<&str>, max: usize) -> DbResult<Option<String>> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.chars().count() > max {
        return Err(DatabaseError::invalid("Contact field is too long"));
    }
    Ok(Some(value.to_string()))
}

fn contact_extras(
    row: &rusqlite::Row<'_>,
    start: usize,
) -> rusqlite::Result<(Option<String>, KeepInTouch, Option<String>, Option<String>)> {
    Ok((
        row.get(start)?,
        KeepInTouch {
            interval_days: row.get(start + 1)?,
            started_at: row.get(start + 2)?,
            snoozed_until: row.get(start + 3)?,
            snoozed_at: row.get(start + 4)?,
            last_touch_at: row.get(start + 5)?,
        },
        row.get(start + 6)?,
        row.get(start + 7)?,
    ))
}

/// Validates and trims a contact phone number. Preserves formatting (spaces,
/// dashes, parentheses, `+`, extensions) while rejecting control characters,
/// overlong strings, and values without at least three digits.
pub(crate) fn normalize_phone(value: Option<&str>) -> DbResult<Option<String>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    if raw.chars().any(char::is_control) {
        return Err(DatabaseError::invalid("Enter a valid phone number"));
    }
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > MAX_PHONE_LENGTH {
        return Err(DatabaseError::invalid("Phone number is too long"));
    }
    if value.bytes().filter(u8::is_ascii_digit).count() < 3 {
        return Err(DatabaseError::invalid("Enter a valid phone number"));
    }
    Ok(Some(value.to_string()))
}

pub(crate) fn strip_phone_punctuation(value: &str) -> String {
    value
        .chars()
        .filter(|character| !matches!(character, ' ' | '-' | '(' | ')' | '.' | '+'))
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn phone_search_digits(needle: &str) -> String {
    let trimmed = needle.trim();
    if trimmed.is_empty()
        || !trimmed.bytes().any(|byte| byte.is_ascii_digit())
        || !trimmed.chars().all(|character| {
            character.is_ascii_digit() || matches!(character, ' ' | '-' | '(' | ')' | '.' | '+')
        })
    {
        return String::new();
    }
    strip_phone_punctuation(trimmed)
}

fn parse_instant(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|value| value.with_timezone(&Utc))
}

/// A remembered zone must be a real IANA name, so a bad value can never reach
/// the proposed-time checks.
pub(crate) fn validate_time_zone(zone: &str) -> DbResult<String> {
    let zone = zone.trim();
    if zone.len() > 64 || zone.parse::<chrono_tz::Tz>().is_err() {
        return Err(DatabaseError::invalid("Choose a valid timezone"));
    }
    Ok(zone.to_string())
}

pub(crate) fn validate_keep_in_touch_days(days: i64) -> DbResult<()> {
    if (1..=MAX_KEEP_IN_TOUCH_DAYS).contains(&days) {
        Ok(())
    } else {
        Err(DatabaseError::invalid(format!(
            "Keep in touch every 1 to {MAX_KEEP_IN_TOUCH_DAYS} days"
        )))
    }
}

/// Checks settings that arrive whole, from sync or a settings import.
pub(crate) fn validate_keep_in_touch(value: &KeepInTouch) -> DbResult<()> {
    if let Some(days) = value.interval_days {
        validate_keep_in_touch_days(days)?;
    }
    for instant in [
        &value.started_at,
        &value.snoozed_until,
        &value.snoozed_at,
        &value.last_touch_at,
    ]
    .into_iter()
    .flatten()
    {
        if parse_instant(instant).is_none() {
            return Err(DatabaseError::invalid(
                "Keep-in-touch dates must be RFC 3339 timestamps",
            ));
        }
    }
    Ok(())
}

/// Accepts `MM-DD`, or `YYYY-MM-DD` when the year is known. February 29 is
/// allowed without a year.
pub(crate) fn normalize_birthday(value: Option<&str>) -> DbResult<Option<String>> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let valid = match value.len() {
        5 => NaiveDate::parse_from_str(&format!("2000-{value}"), "%Y-%m-%d").is_ok(),
        10 => NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok_and(|date| {
            use chrono::Datelike;
            (1900..=Utc::now().year()).contains(&date.year())
        }),
        _ => false,
    };
    if valid {
        Ok(Some(value.to_string()))
    } else {
        Err(DatabaseError::invalid(
            "Enter a birthday as MM-DD or YYYY-MM-DD",
        ))
    }
}

/// When the next keep-in-touch reminder falls due, or `None` when reminders
/// are off. A touch is the newest of any mail either way (`last_mail_at`)
/// and a hand-logged touch. Without any touch the interval counts from when
/// reminders were turned on. A snooze wins until a touch newer than it.
pub(crate) fn keep_in_touch_due_at(
    value: &KeepInTouch,
    last_mail_at: Option<&str>,
) -> Option<String> {
    let days = value.interval_days?;
    let last_touch = [last_mail_at, value.last_touch_at.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(parse_instant)
        .max();
    if let Some(until) = value.snoozed_until.as_deref().and_then(parse_instant) {
        let snoozed_at = value.snoozed_at.as_deref().and_then(parse_instant);
        let superseded = matches!((last_touch, snoozed_at), (Some(touch), Some(at)) if touch > at);
        if !superseded {
            return Some(until.to_rfc3339());
        }
    }
    let base = last_touch.or_else(|| value.started_at.as_deref().and_then(parse_instant))?;
    Some((base + Duration::days(days)).to_rfc3339())
}

/// Validates and writes a profile on an existing transaction. Import and merge
/// use this same validation so a rejected batch leaves no partial changes.
pub(super) fn save_contact_on(
    tx: &rusqlite::Transaction,
    request: &SaveContactRequest,
) -> DbResult<String> {
    let generated_id = request
        .id
        .as_deref()
        .is_none_or(|id| id.starts_with("derived:"));
    let mut id = request
        .id
        .as_deref()
        .filter(|id| !id.starts_with("derived:"))
        .map(ToOwned::to_owned)
        .or_else(|| {
            request.addresses.first().map(|email| {
                let digest = Sha256::digest(email.trim().to_ascii_lowercase().as_bytes());
                format!(
                    "contact:{}",
                    digest
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>()
                )
            })
        })
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    if id.trim().is_empty() || id.len() > 128 {
        return Err(DatabaseError::invalid("Contact id is invalid"));
    }
    let name = clean_contact_text(request.display_name.as_deref(), 200)?;
    let role = clean_contact_text(request.role.as_deref(), 200)?;
    let company = clean_contact_text(request.company.as_deref(), 200)?;
    let phone = normalize_phone(request.phone.as_deref())?;
    let location = clean_contact_text(request.location.as_deref(), 200)?
        .or_else(|| request.location.is_some().then(String::new));
    let bio = clean_contact_text(request.bio.as_deref(), 4000)?;
    let notes = clean_contact_text(request.notes.as_deref(), 8000)?;
    let birthday = normalize_birthday(request.birthday.as_deref())?;
    if let Some(keep_in_touch) = &request.keep_in_touch {
        validate_keep_in_touch(keep_in_touch)?;
    }
    let replace_time_zone = request.time_zone.is_some();
    let time_zone = match request.time_zone.as_ref().and_then(Option::as_deref) {
        Some(zone) => Some(validate_time_zone(zone)?),
        None => None,
    };
    let replace_keep_in_touch = request.keep_in_touch.is_some();
    let keep_in_touch = request.keep_in_touch.clone().unwrap_or_default();
    let mut addresses = Vec::new();
    for raw in &request.addresses {
        let email = raw.trim().to_ascii_lowercase();
        if !email.contains('@') || email.len() > 320 || email.chars().any(char::is_whitespace) {
            return Err(DatabaseError::invalid("Enter a valid email address"));
        }
        if !addresses.iter().any(|value: &String| value == &email) {
            addresses.push(email);
        }
    }
    if addresses.is_empty() {
        return Err(DatabaseError::invalid(
            "A contact needs at least one email address",
        ));
    }
    if request.links.len() > 20 {
        return Err(DatabaseError::invalid(
            "A contact can have at most 20 links",
        ));
    }
    let mut links = Vec::new();
    for link in &request.links {
        let value = link.trim();
        let parsed = url::Url::parse(value)
            .map_err(|_| DatabaseError::invalid("Enter a valid https link"))?;
        if parsed.scheme() != "https" || parsed.host_str().is_none() || value.len() > 2048 {
            return Err(DatabaseError::invalid(
                "Contact links must be valid https URLs",
            ));
        }
        links.push(value.to_string());
    }
    if let Some(photo) = request.photo_data.as_deref() {
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, photo)
            .map_err(|_| DatabaseError::invalid("Contact photo is invalid"))?;
        crate::image_format::validate_contact_photo(&bytes).map_err(DatabaseError::Validation)?;
    }
    let links_json = serde_json::to_string(&links).map_err(super::serialization_error)?;
    {
        // The address-derived ID is convenient for a first save, but an
        // address can later be removed and claimed by someone else. Keep
        // re-saving the same contact stable when it still owns an address;
        // otherwise avoid turning a hash collision into an upsert that
        // would replace the unrelated profile.
        if generated_id {
            let id_exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM contacts WHERE id=?1)",
                [&id],
                |row| row.get(0),
            )?;
            if id_exists {
                let mut owns_requested_address = false;
                for email in &addresses {
                    let owner: Option<String> = tx
                        .query_row(
                            "SELECT contact_id FROM contact_addresses WHERE email=?1",
                            [email],
                            |row| row.get(0),
                        )
                        .optional()?;
                    if owner.as_deref() == Some(id.as_str()) {
                        owns_requested_address = true;
                        break;
                    }
                }
                if !owns_requested_address {
                    id = Uuid::new_v4().to_string();
                }
            }
        }
        for email in &addresses {
            let existing: Option<String> = tx
                .query_row(
                    "SELECT contact_id FROM contact_addresses WHERE email=?1",
                    [email],
                    |row| row.get(0),
                )
                .optional()?;
            if existing.as_deref().is_some_and(|owner| owner != id) {
                return Err(DatabaseError::invalid("That address already belongs to another saved contact. Remove it there before linking it here."));
            }
        }
        tx.execute("INSERT INTO contacts(id,display_name,role,company,location,bio,notes,links_json,photo_data,favorite,updated_at,birthday,kit_interval_days,kit_started_at,kit_snoozed_until,kit_snoozed_at,kit_last_touch_at,time_zone,phone) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?19,?21) ON CONFLICT(id) DO UPDATE SET display_name=excluded.display_name,role=excluded.role,company=excluded.company,location=excluded.location,bio=excluded.bio,notes=excluded.notes,links_json=excluded.links_json,photo_data=excluded.photo_data,favorite=excluded.favorite,updated_at=excluded.updated_at,birthday=excluded.birthday,
                kit_interval_days=CASE WHEN ?18 THEN excluded.kit_interval_days ELSE contacts.kit_interval_days END,
                kit_started_at=CASE WHEN ?18 THEN excluded.kit_started_at ELSE contacts.kit_started_at END,
                kit_snoozed_until=CASE WHEN ?18 THEN excluded.kit_snoozed_until ELSE contacts.kit_snoozed_until END,
                kit_snoozed_at=CASE WHEN ?18 THEN excluded.kit_snoozed_at ELSE contacts.kit_snoozed_at END,
                kit_last_touch_at=CASE WHEN ?18 THEN excluded.kit_last_touch_at ELSE contacts.kit_last_touch_at END,
                time_zone=CASE WHEN ?20 THEN excluded.time_zone ELSE contacts.time_zone END,
                phone=excluded.phone",params![id,name,role,company,location,bio,notes,links_json,request.photo_data,request.favorite,Utc::now().to_rfc3339(),birthday,keep_in_touch.interval_days,keep_in_touch.started_at,keep_in_touch.snoozed_until,keep_in_touch.snoozed_at,keep_in_touch.last_touch_at,replace_keep_in_touch,time_zone,replace_time_zone,phone])?;
        tx.execute("DELETE FROM contact_addresses WHERE contact_id=?1", [&id])?;
        for (position, email) in addresses.iter().enumerate() {
            insert_contact_address(tx, &id, email, position as i64)?;
        }
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit(days: i64) -> KeepInTouch {
        KeepInTouch {
            interval_days: Some(days),
            started_at: Some("2026-09-01T00:00:00+00:00".into()),
            ..KeepInTouch::default()
        }
    }

    #[test]
    fn addresses_keep_their_saved_order_with_the_primary_first() {
        let database = Database::open_memory();
        let request = |id: Option<String>, addresses: &[&str]| SaveContactRequest {
            id,
            display_name: Some("Zed".into()),
            role: None,
            company: None,
            phone: None,
            location: None,
            bio: None,
            notes: None,
            links: Vec::new(),
            photo_data: None,
            favorite: false,
            addresses: addresses.iter().map(|value| value.to_string()).collect(),
            birthday: None,
            keep_in_touch: None,
            time_zone: None,
        };
        let saved = database
            .save_contact_profile(&request(None, &["zed@work.example", "Zed@Home.example"]))
            .unwrap();
        assert_eq!(
            saved.addresses,
            vec!["zed@work.example", "zed@home.example"]
        );
        let saved = database
            .save_contact_profile(&request(
                Some(saved.id),
                &["zed@home.example", "zed@work.example"],
            ))
            .unwrap();
        assert_eq!(
            saved.addresses,
            vec!["zed@home.example", "zed@work.example"]
        );
        assert_eq!(
            database
                .get_contact_profile(&saved.id)
                .unwrap()
                .unwrap()
                .addresses,
            saved.addresses
        );
        assert_eq!(
            database.list_saved_contact_profiles().unwrap()[0].addresses,
            saved.addresses
        );
        assert_eq!(
            database.list_contact_profiles("", 10).unwrap()[0].addresses,
            saved.addresses
        );
    }

    // New saved-contact ids are persisted and synced between devices, so the
    // SHA-256 they derive from must never drift across crate upgrades.
    #[test]
    fn a_new_contact_id_is_the_sha256_of_its_normalized_primary_address() {
        let database = Database::open_memory();
        let saved = database
            .save_contact_profile(&SaveContactRequest {
                id: None,
                display_name: Some("Jane".into()),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: vec!["  Jane@Example.com ".into()],
                birthday: None,
                keep_in_touch: None,
                time_zone: None,
            })
            .unwrap();
        assert_eq!(
            saved.id,
            "contact:8c87b489ce35cf2e2f39f80e282cb2e804932a56a213983eeeb428407d43b52d"
        );
    }

    #[test]
    fn due_date_is_off_without_an_interval() {
        let value = KeepInTouch {
            interval_days: None,
            ..kit(7)
        };
        assert_eq!(
            keep_in_touch_due_at(&value, Some("2026-09-20T00:00:00Z")),
            None
        );
    }

    #[test]
    fn due_date_counts_from_the_start_without_any_touch() {
        assert_eq!(
            keep_in_touch_due_at(&kit(14), None).as_deref(),
            Some("2026-09-15T00:00:00+00:00")
        );
    }

    #[test]
    fn due_date_counts_from_the_newest_mail_or_logged_touch() {
        let mut value = kit(7);
        assert_eq!(
            keep_in_touch_due_at(&value, Some("2026-09-20T10:00:00Z")).as_deref(),
            Some("2026-09-27T10:00:00+00:00")
        );
        value.last_touch_at = Some("2026-09-25T08:00:00+00:00".into());
        assert_eq!(
            keep_in_touch_due_at(&value, Some("2026-09-20T10:00:00Z")).as_deref(),
            Some("2026-10-02T08:00:00+00:00")
        );
        // An older logged touch does not pull the due date back.
        assert_eq!(
            keep_in_touch_due_at(&value, Some("2026-09-30T00:00:00Z")).as_deref(),
            Some("2026-10-07T00:00:00+00:00")
        );
    }

    #[test]
    fn snooze_holds_until_a_newer_touch_supersedes_it() {
        let mut value = kit(7);
        value.snoozed_at = Some("2026-09-21T00:00:00+00:00".into());
        value.snoozed_until = Some("2026-10-15T00:00:00+00:00".into());
        // Mail before the snooze leaves it in place.
        assert_eq!(
            keep_in_touch_due_at(&value, Some("2026-09-20T00:00:00Z")).as_deref(),
            Some("2026-10-15T00:00:00+00:00")
        );
        // Mail exactly at the snooze time is not newer.
        assert_eq!(
            keep_in_touch_due_at(&value, Some("2026-09-21T00:00:00Z")).as_deref(),
            Some("2026-10-15T00:00:00+00:00")
        );
        // Newer mail cancels the snooze and restarts the interval.
        assert_eq!(
            keep_in_touch_due_at(&value, Some("2026-09-22T00:00:00Z")).as_deref(),
            Some("2026-09-29T00:00:00+00:00")
        );
    }

    #[test]
    fn interval_limits_accept_the_bounds_and_reject_beyond_them() {
        assert!(validate_keep_in_touch_days(0).is_err());
        assert!(validate_keep_in_touch_days(1).is_ok());
        assert!(validate_keep_in_touch_days(MAX_KEEP_IN_TOUCH_DAYS - 1).is_ok());
        assert!(validate_keep_in_touch_days(MAX_KEEP_IN_TOUCH_DAYS).is_ok());
        assert!(validate_keep_in_touch_days(MAX_KEEP_IN_TOUCH_DAYS + 1).is_err());
    }

    #[test]
    fn keep_in_touch_settings_reject_malformed_timestamps() {
        let mut value = kit(30);
        validate_keep_in_touch(&value).unwrap();
        value.snoozed_until = Some("2026-10-15".into());
        assert!(validate_keep_in_touch(&value).is_err());
    }

    #[test]
    fn phone_numbers_accept_formatted_numbers_and_reject_control_chars_or_overlong_values() {
        assert_eq!(
            normalize_phone(Some("  +1 (555) 123-4567 ext. 42  "))
                .unwrap()
                .as_deref(),
            Some("+1 (555) 123-4567 ext. 42")
        );
        assert_eq!(
            normalize_phone(Some("555")).unwrap().as_deref(),
            Some("555")
        );
        assert_eq!(
            normalize_phone(Some(&"5".repeat(MAX_PHONE_LENGTH)))
                .unwrap()
                .as_deref(),
            Some("5".repeat(MAX_PHONE_LENGTH).as_str())
        );
        assert_eq!(normalize_phone(Some("   ")).unwrap(), None);
        assert_eq!(normalize_phone(None).unwrap(), None);
        for invalid in [
            "12",
            "no digits here",
            "555-1234\nINJECTED",
            "555-1234\r",
            &"5".repeat(MAX_PHONE_LENGTH + 1),
        ] {
            assert!(normalize_phone(Some(invalid)).is_err(), "{invalid}");
        }
    }

    #[test]
    fn birthdays_accept_month_day_with_or_without_a_year() {
        assert_eq!(
            normalize_birthday(Some(" 12-09 ")).unwrap().as_deref(),
            Some("12-09")
        );
        assert_eq!(
            normalize_birthday(Some("1984-12-09")).unwrap().as_deref(),
            Some("1984-12-09")
        );
        assert_eq!(
            normalize_birthday(Some("02-29")).unwrap().as_deref(),
            Some("02-29")
        );
        assert_eq!(normalize_birthday(Some("")).unwrap(), None);
        assert_eq!(normalize_birthday(None).unwrap(), None);
        for invalid in [
            "13-01",
            "02-30",
            "2023-02-29",
            "1899-12-31",
            "9999-01-01",
            "Dec 9",
            "12/09",
        ] {
            assert!(normalize_birthday(Some(invalid)).is_err(), "{invalid}");
        }
    }
}

/// Stores one of a contact's addresses at `position`. Used by local saves
/// and settings import.
pub(super) fn insert_contact_address(
    connection: &rusqlite::Connection,
    contact_id: &str,
    email: &str,
    position: i64,
) -> DbResult<()> {
    connection.execute(
        "INSERT INTO contact_addresses(contact_id,email,position) VALUES(?1,?2,?3)",
        params![contact_id, email, position],
    )?;
    Ok(())
}

/// Settings import: clears every contact before the file's are added.
pub(super) fn delete_all_contacts(connection: &rusqlite::Connection) -> DbResult<()> {
    connection.execute("DELETE FROM contacts", [])?;
    Ok(())
}

/// Settings import: adds one contact from the file, keep-in-touch included.
pub(super) fn insert_imported_contact(
    connection: &rusqlite::Connection,
    contact: &crate::transfer::TransferContact,
) -> DbResult<()> {
    let kit = &contact.keep_in_touch;
    connection.execute("INSERT INTO contacts(id,display_name,role,company,location,bio,notes,links_json,photo_data,favorite,updated_at,birthday,kit_interval_days,kit_started_at,kit_snoozed_until,kit_snoozed_at,kit_last_touch_at,time_zone,phone) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",params![contact.id,contact.display_name,contact.role,contact.company,contact.location,contact.bio,contact.notes,serde_json::to_string(&contact.links).map_err(super::serialization_error)?,contact.photo_data,contact.favorite,Utc::now().to_rfc3339(),contact.birthday,kit.interval_days,kit.started_at,kit.snoozed_until,kit.snoozed_at,kit.last_touch_at,contact.time_zone,contact.phone])?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/contacts.rs"]
mod regression_tests;
