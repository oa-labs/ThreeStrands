//! Brings the account's server drafts into local drafts
//! (`docs/server-drafts-design.md`, "Pull and import"). A draft created or
//! edited in another app, or on another device, appears in **Drafts**; one
//! deleted elsewhere leaves, unless this device has edits the server hasn't
//! seen. When both sides changed, the server's version is held back and the
//! user picks one.
use crate::clock::unix_millis;
use std::{collections::HashMap, path::Path, sync::Arc};

use mail_parser::{Address, MessageParser, MimeHeaders, PartType};
use uuid::Uuid;

use crate::{
    correspondence::{Attachment, Correspondence, Draft},
    draft_push::{server_message_local_part, DraftEvent, Link},
    limits::MAX_ATTACHMENT_BYTES,
    provider::{FetchedServerDraft, MailProvider, ProviderError, ProviderResult, ServerDraft},
};

/// How often each account's server drafts are listed.
pub const DRAFT_PULL_INTERVAL_MS: i64 = 60_000;
/// The least time between pulls the window asks for by coming to the front,
/// so switching between windows doesn't list drafts every time.
pub const FOCUS_PULL_MIN_INTERVAL_MS: i64 = 15_000;
/// The longest wait between pulls of an account whose listing keeps failing,
/// matching how far mail sync backs off.
pub const MAX_DRAFT_PULL_BACKOFF_MS: i64 = 5 * 60_000;
/// The largest draft body this device imports; the composer refuses larger.
const MAX_IMPORTED_BODY_BYTES: usize = 2 * 1024 * 1024;

/// The local draft id a server copy names in its `Message-ID`, when it is one
/// ThreeStrands wrote.
fn draft_id_from_message_id(message_id: &str) -> Option<String> {
    let local = message_id.trim_matches(['<', '>']).split('@').next()?;
    let id = local.strip_prefix("draft-")?;
    Uuid::parse_str(id).ok()?;
    (server_message_local_part(id) == local).then(|| id.to_string())
}

fn format_addresses(address: Option<&Address>) -> String {
    address
        .into_iter()
        .flat_map(|list| list.iter())
        .filter_map(|addr| {
            let email = addr.address()?;
            Some(
                match addr.name().map(str::trim).filter(|name| !name.is_empty()) {
                    Some(name) if name.contains([',', ';', '<', '>', '@', '"', '(', ')']) => {
                        format!("\"{}\" <{email}>", name.replace(['"', '\\'], ""))
                    }
                    Some(name) => format!("{name} <{email}>"),
                    None => email.to_string(),
                },
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Turns a server copy into a local draft. `base` is the local draft it
/// replaces, whose ThreeStrands-only fields survive; a signature or
/// forwarded message is part of the server copy's body, so neither stays
/// structured (`docs/server-drafts-design.md`, "Fields email can't carry").
/// Attachment bytes are written under `root`.
pub fn draft_from_server_copy(
    fetched: &FetchedServerDraft,
    account: &str,
    id: &str,
    base: Option<&Draft>,
    root: &Path,
) -> Result<Draft, String> {
    let message = MessageParser::default()
        .parse(&fetched.raw)
        .ok_or("The server returned a draft that isn't a valid message")?;
    let subject = message
        .subject()
        .unwrap_or_default()
        .replace(['\r', '\n'], " ");
    let body = message
        .body_text(0)
        .map(|text| text.into_owned())
        .unwrap_or_default();
    // Only an authored HTML part: mail-parser renders plain text as HTML when
    // there is none, which would turn a plain draft into a formatted one.
    let body_html = match message.html_part(0).map(|part| &part.body) {
        Some(PartType::Html(html)) => html.to_string(),
        _ => String::new(),
    };
    if body.len() + body_html.len() > MAX_IMPORTED_BODY_BYTES {
        return Err("The draft on the server is too large to open here".into());
    }
    let reply_id = message
        .in_reply_to()
        .as_text_list()
        .and_then(|ids| ids.first().map(|id| id.to_string()))
        .filter(|id| !id.contains(['\r', '\n']));
    let references = message
        .references()
        .as_text_list()
        .map(|ids| {
            ids.iter()
                .map(|id| id.to_string())
                .filter(|id| !id.contains(['\r', '\n']))
                .collect()
        })
        .unwrap_or_default();
    let sender = message
        .from()
        .and_then(|from| from.first())
        .and_then(|from| from.address())
        .map(str::to_string);
    // Preserve the server author's From even for a newly imported alias
    // draft. The sending allowlist rejects a removed/unknown identity later;
    // silently replacing it with the primary address would change intent.
    let from = sender.filter(|sender| !sender.eq_ignore_ascii_case(account));

    let mut attachments = Vec::new();
    let mut total = 0_usize;
    for part in message.attachments() {
        let bytes = part.contents();
        total += bytes.len();
        if total > MAX_ATTACHMENT_BYTES {
            return Err("The draft's attachments exceed the 18 MB local limit".into());
        }
        let mime = part
            .content_type()
            .map(|kind| match kind.subtype() {
                Some(subtype) => format!("{}/{subtype}", kind.ctype()),
                None => kind.ctype().to_string(),
            })
            .unwrap_or_else(|| "application/octet-stream".into());
        let content_id = part
            .content_id()
            .map(|cid| cid.trim_matches(['<', '>']).to_string());
        let inline = content_id
            .as_deref()
            .is_some_and(|cid| body_html.contains(&format!("cid:{cid}")));
        let attachment = Attachment {
            id: Uuid::new_v4().to_string(),
            name: part.attachment_name().unwrap_or("attachment").to_string(),
            size: bytes.len() as u64,
            mime,
            ready: true,
            message_id: None,
            provider_id: None,
            inline,
            content_id: content_id.filter(|_| inline),
        };
        std::fs::write(root.join(&attachment.id), bytes).map_err(|error| error.to_string())?;
        attachments.push(attachment);
    }

    Ok(Draft {
        id: id.to_string(),
        revision: base.map_or(1, |base| base.revision + 1),
        account: account.to_string(),
        from,
        // A draft pulled from the server carries no local signing
        // choice; it inherits the identity preference when sent.
        sign: base.and_then(|base| base.sign),
        mode: base.map(|base| base.mode.clone()).unwrap_or_else(|| {
            if reply_id.is_some() {
                "reply".into()
            } else {
                "new".into()
            }
        }),
        source_id: base.and_then(|base| base.source_id.clone()),
        thread_id: fetched.thread_id.clone(),
        reply_id,
        references,
        to: format_addresses(message.to()),
        cc: format_addresses(message.cc()),
        bcc: format_addresses(message.bcc()),
        subject,
        body,
        body_html,
        signature: None,
        forwarded_content: None,
        forwarded_edit: None,
        follow_up_task_id: base.and_then(|base| base.follow_up_task_id.clone()),
        completes_task_id: base.and_then(|base| base.completes_task_id.clone()),
        offered_times: base
            .map(|base| base.offered_times.clone())
            .unwrap_or_default(),
        attachments,
        updated_at: unix_millis(),
        server_draft: None,
    })
}

/// When an account's server drafts were last listed, and how many listings
/// in a row have failed since one succeeded.
#[derive(Debug, Default)]
pub struct DraftPullSchedule {
    last_at: Option<i64>,
    failures: u32,
}

impl DraftPullSchedule {
    /// Whether to list the account's drafts at `at`. `force` is the window
    /// coming to the front; it never overrides the backoff after a failure,
    /// because a server refusing requests is not helped by asking sooner.
    fn due(&self, at: i64, force: bool) -> bool {
        let Some(last) = self.last_at else {
            return true;
        };
        let elapsed = at - last;
        if self.failures > 0 {
            return elapsed >= draft_pull_backoff(self.failures);
        }
        elapsed >= DRAFT_PULL_INTERVAL_MS || (force && elapsed >= FOCUS_PULL_MIN_INTERVAL_MS)
    }
}

/// The wait after `failures` failed listings in a row: doubling from the
/// ordinary interval, up to [`MAX_DRAFT_PULL_BACKOFF_MS`].
fn draft_pull_backoff(failures: u32) -> i64 {
    (DRAFT_PULL_INTERVAL_MS << failures.min(8)).min(MAX_DRAFT_PULL_BACKOFF_MS)
}

/// What a pull did to one server draft.
#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    Unchanged,
    Changed,
    Conflict,
}

impl Correspondence {
    /// Lists `account`'s server drafts and brings changes made elsewhere into
    /// local drafts. Returns whether any local draft changed. The worker
    /// pulls through [`Self::pull_due_accounts`], which also schedules.
    #[cfg(test)]
    pub async fn pull_server_drafts(
        &self,
        account: &str,
        provider: &dyn MailProvider,
    ) -> Result<bool, String> {
        let listed = match provider.list_server_drafts().await {
            Ok(listed) => listed,
            Err(error) => {
                log::warn!(target: "drafts", "listing server drafts failed: {error}");
                return Ok(false);
            }
        };
        self.apply_listed_drafts(account, provider, &listed).await
    }

    /// Brings the server drafts `listed` for `account` into local drafts.
    /// Returns whether any local draft changed.
    async fn apply_listed_drafts(
        &self,
        account: &str,
        provider: &dyn MailProvider,
        listed: &[ServerDraft],
    ) -> Result<bool, String> {
        let account_name = account.to_string();
        let links = self
            .database_task(move |database| database.account_draft_links(&account_name))
            .await?;
        let by_server: HashMap<&str, &Link> = links
            .iter()
            .filter_map(|link| link.server_id.as_deref().map(|id| (id, link)))
            .collect();
        let mut changed = false;
        for server in listed {
            let link = by_server.get(server.id.as_str()).copied();
            if link.is_some_and(|link| {
                link.server_version.is_some() && link.server_version == server.version
            }) {
                continue;
            }
            match self.pull_one(account, provider, server, link).await {
                Ok(Applied::Unchanged) => {}
                Ok(Applied::Changed) => changed = true,
                Ok(Applied::Conflict) => {
                    changed = true;
                    let local = match link {
                        Some(link) => {
                            let draft_id = link.draft_id.clone();
                            self.database_task(move |database| database.local_draft(&draft_id))
                                .await
                                .ok()
                                .flatten()
                        }
                        None => None,
                    };
                    if let Some(draft) = local {
                        self.notify_conflict(&draft);
                    }
                }
                Err(error) => {
                    log::warn!(target: "drafts", "importing a server draft failed: {error}")
                }
            }
        }
        let listed_ids: std::collections::HashSet<&str> =
            listed.iter().map(|server| server.id.as_str()).collect();
        for link in links.into_iter().filter(|link| {
            link.server_id
                .as_deref()
                .is_some_and(|id| !listed_ids.contains(id))
        }) {
            changed |= self
                .database_task(move |database| database.server_copy_deleted(&link))
                .await?;
        }
        Ok(changed)
    }

    async fn pull_one(
        &self,
        account: &str,
        provider: &dyn MailProvider,
        server: &ServerDraft,
        link: Option<&Link>,
    ) -> Result<Applied, String> {
        let fetched = match provider.fetch_server_draft(&server.id).await {
            Ok(fetched) => fetched,
            // Deleted between listing and fetching: the next pull sees it gone.
            Err(ProviderError::NotFound) => return Ok(Applied::Unchanged),
            Err(error) => return Err(error.to_string()),
        };
        // Resolve the local draft id on a blocking thread: naming
        // the copy parses its headers, and adopting it touches the
        // database. A copy this device discarded still pulls as
        // unchanged, exactly as before.
        enum Named {
            Draft(String),
            Gone,
        }
        let draft_id = match link {
            Some(link) => link.draft_id.clone(),
            None => {
                let database = self.database.clone();
                let raw = fetched.raw.clone();
                let server_id = server.id.clone();
                let named = crate::run_database_task(move || -> Result<Named, String> {
                    let named = MessageParser::default()
                        .parse_headers(&raw)
                        .and_then(|message| {
                            message.message_id().and_then(draft_id_from_message_id)
                        });
                    match named {
                        Some(id)
                            if database
                                .draft_left_this_device(&id)
                                .map_err(|e| e.to_string())? =>
                        {
                            Ok(Named::Gone)
                        }
                        Some(id) => {
                            // This device's draft, created before it learned the server id.
                            let local = database.local_draft(&id).map_err(|e| e.to_string())?;
                            if local.is_some() {
                                database
                                    .adopt_server_copy(&id, &server_id)
                                    .map_err(|e| e.to_string())?;
                            }
                            Ok(Named::Draft(id))
                        }
                        None => Ok(Named::Draft(Uuid::new_v4().to_string())),
                    }
                })
                .await
                .map_err(|error| error.to_string())?;
                match named {
                    Named::Gone => return Ok(Applied::Unchanged),
                    Named::Draft(id) => id,
                }
            }
        };
        // Discarded here; its copy is about to be deleted, or Undo restores it.
        enum Base {
            Import(Option<Draft>),
            Skip,
        }
        let base = {
            let database = self.database.clone();
            let lookup = draft_id.clone();
            let lookup_account = account.to_string();
            let checked = crate::run_database_task(move || -> Result<Base, String> {
                if database
                    .draft_is_discarded(&lookup)
                    .map_err(|e| e.to_string())?
                {
                    return Ok(Base::Skip);
                }
                let base = database.local_draft(&lookup).map_err(|e| e.to_string())?;
                if base.as_ref().is_some_and(|b| b.account != lookup_account) {
                    return Ok(Base::Skip);
                }
                Ok(Base::Import(base))
            })
            .await
            .map_err(|error| error.to_string())?;
            match checked {
                Base::Import(base) => base,
                Base::Skip => return Ok(Applied::Unchanged),
            }
        };
        // Parsing the copy and writing its attachment files, then
        // applying it, run together on a blocking thread.
        let database = self.database.clone();
        let account = account.to_string();
        let root = self.root.clone();
        crate::run_database_task(move || -> Result<Applied, String> {
            let imported =
                draft_from_server_copy(&fetched, &account, &draft_id, base.as_ref(), &root)?;
            database
                .apply_server_draft(&imported, &fetched.draft)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|error| error.to_string())
    }

    /// Fetches the server's version of `draft` and holds it for the user,
    /// because both sides changed it. Called before a push would overwrite it.
    pub async fn hold_server_conflict(
        &self,
        provider: &dyn MailProvider,
        draft: &Draft,
        server_id: &str,
    ) -> ProviderResult<()> {
        let fetched = provider.fetch_server_draft(server_id).await?;
        // Parsing the copy, writing its attachment files, and
        // applying it run together on a blocking thread.
        {
            let database = self.database.clone();
            let account = draft.account.clone();
            let draft_id = draft.id.clone();
            let base = draft.clone();
            let root = self.root.clone();
            tokio::task::spawn_blocking(move || -> Result<(), String> {
                let imported =
                    draft_from_server_copy(&fetched, &account, &draft_id, Some(&base), &root)?;
                database
                    .apply_server_draft(&imported, &fetched.draft)
                    .map_err(|error| error.to_string())?;
                Ok(())
            })
            .await
            .map_err(|error| ProviderError::Other(error.to_string()))?
            .map_err(ProviderError::Other)?;
        }
        (self.draft_events)(DraftEvent::ListChanged);
        Ok(())
    }

    fn notify_conflict(&self, draft: &Draft) {
        (self.draft_events)(DraftEvent::Status(crate::draft_push::ServerDraftEvent {
            id: draft.id.clone(),
            revision: draft.revision,
            status: crate::draft_push::ServerDraftStatus {
                state: "conflict".into(),
                error: None,
            },
        }));
    }

    /// Pulls every connected account that keeps server drafts and is due.
    /// An account waiting to be reconnected is skipped: its server would
    /// refuse every listing until the user signs in again.
    pub async fn pull_due_accounts(
        &self,
        at: i64,
        providers: &HashMap<String, Arc<dyn MailProvider>>,
        schedules: &mut HashMap<String, DraftPullSchedule>,
        force: bool,
    ) -> Result<(), String> {
        let mut changed = false;
        for (account, provider) in providers {
            if !provider.server_drafts() {
                continue;
            }
            let account_name = account.clone();
            let needs_reauth = self
                .database_task(move |database| database.account_needs_reauth(&account_name))
                .await?;
            if needs_reauth {
                continue;
            }
            let schedule = schedules.entry(account.clone()).or_default();
            if !schedule.due(at, force) {
                continue;
            }
            schedule.last_at = Some(at);
            let listed = match provider.list_server_drafts().await {
                Ok(listed) => {
                    schedule.failures = 0;
                    listed
                }
                Err(error) => {
                    schedule.failures = schedule.failures.saturating_add(1);
                    log::warn!(
                        target: "drafts",
                        "listing server drafts failed; next try in {}s: {error}",
                        draft_pull_backoff(schedule.failures) / 1000
                    );
                    continue;
                }
            };
            changed |= self
                .apply_listed_drafts(account, provider.as_ref(), &listed)
                .await?;
        }
        if changed {
            (self.draft_events)(DraftEvent::ListChanged);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft_push::tests::{Harness, ACCOUNT, PAST_DELAY};

    /// A draft as another app would store it.
    fn message(message_id: &str, subject: &str, body: &str) -> String {
        format!(
            "From: you@example.com\r\nTo: \"Doe, Jane\" <jane@example.com>, sam@example.com\r\nCc: lee@example.com\r\nBcc: hidden@example.com\r\nSubject: {subject}\r\nMessage-ID: <{message_id}>\r\nIn-Reply-To: <original@example.com>\r\nReferences: <root@example.com> <original@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
        )
    }

    fn html_message(message_id: &str) -> String {
        format!(
            "From: you@example.com\r\nTo: jane@example.com\r\nSubject: Styled\r\nMessage-ID: <{message_id}>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"a\"\r\n\r\n--a\r\nContent-Type: text/plain\r\n\r\nHello there\r\n--a\r\nContent-Type: text/html\r\n\r\n<p>Hello <b>there</b></p>\r\n--a--\r\n"
        )
    }

    fn with_attachment(message_id: &str) -> String {
        format!(
            "From: you@example.com\r\nTo: jane@example.com\r\nSubject: Notes\r\nMessage-ID: <{message_id}>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nSee attached\r\n--b\r\nContent-Type: application/pdf; name=\"notes.pdf\"\r\nContent-Disposition: attachment; filename=\"notes.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0x\r\n--b--\r\n"
        )
    }

    fn only_local(harness: &Harness) -> Draft {
        let drafts = harness.db().drafts().unwrap();
        assert_eq!(drafts.len(), 1, "expected exactly one local draft");
        drafts.into_iter().next().unwrap()
    }

    fn fetches(harness: &Harness) -> usize {
        harness
            .server
            .calls()
            .iter()
            .filter(|call| call.starts_with("fetch"))
            .count()
    }

    #[test]
    fn a_new_server_draft_preserves_its_sending_alias_for_review_and_later_validation() {
        let root = crate::test_util::TempDir::named("draft-pull");
        let raw = message("alias-draft@example.org", "Alias draft", "body").replacen(
            "From: you@example.com",
            "From: Work <work@example.org>",
            1,
        );
        let fetched = FetchedServerDraft {
            raw: raw.into_bytes(),
            draft: crate::provider::ServerDraft {
                id: "server-alias".into(),
                version: Some("version".into()),
            },
            thread_id: None,
        };
        let imported =
            draft_from_server_copy(&fetched, "you@example.com", "local-id", None, root.path())
                .unwrap();
        assert_eq!(imported.from.as_deref(), Some("work@example.org"));
    }

    #[test]
    fn only_message_ids_threestrands_wrote_name_a_local_draft() {
        let id = "8a7c4c4e-3d1f-4a43-9f3e-2b1d7c8e9f00";
        assert_eq!(
            draft_id_from_message_id(&format!("<draft-{id}@threestrands.local>")).as_deref(),
            Some(id)
        );
        assert_eq!(
            draft_id_from_message_id(&format!("draft-{id}@example.org")).as_deref(),
            Some(id)
        );
        assert_eq!(
            draft_id_from_message_id("draft-not-a-uuid@threestrands.local"),
            None
        );
        assert_eq!(draft_id_from_message_id("CAF1234@mail.gmail.com"), None);
        assert_eq!(
            draft_id_from_message_id(&format!("op-draft-{id}@threestrands.local")),
            None
        );
    }

    #[tokio::test]
    async fn a_draft_written_in_another_app_appears_with_its_headers_and_thread() {
        let harness = Harness::new();
        harness.server.write_elsewhere(
            "g-1",
            &message("CAF1@mail.gmail.com", "Lunch?", "Are you free Friday?"),
            Some("t-9"),
        );
        assert!(harness.pull().await);
        let draft = only_local(&harness);
        assert_eq!(draft.account, ACCOUNT);
        assert_eq!(draft.subject, "Lunch?");
        assert!(draft.body.contains("Are you free Friday?"));
        assert_eq!(
            draft.to,
            "\"Doe, Jane\" <jane@example.com>, sam@example.com"
        );
        assert_eq!(draft.cc, "lee@example.com");
        assert_eq!(draft.bcc, "hidden@example.com");
        assert_eq!(draft.reply_id.as_deref(), Some("original@example.com"));
        assert_eq!(
            draft.references,
            ["root@example.com", "original@example.com"]
        );
        assert_eq!(draft.thread_id.as_deref(), Some("t-9"));
        assert_eq!(draft.mode, "reply");
        assert_eq!(harness.state(&draft), "saved");

        assert!(
            !harness.pull().await,
            "an unchanged copy is not fetched again"
        );
        assert_eq!(fetches(&harness), 1);
    }

    #[tokio::test]
    async fn a_plain_draft_stays_plain_and_a_formatted_one_keeps_its_html() {
        let harness = Harness::new();
        harness.server.write_elsewhere(
            "g-1",
            &message("CAF6@mail.gmail.com", "Plain", "Just text"),
            None,
        );
        harness
            .server
            .write_elsewhere("g-2", &html_message("CAF7@mail.gmail.com"), None);
        harness.pull().await;
        let drafts = harness.db().drafts().unwrap();
        let plain = drafts
            .iter()
            .find(|draft| draft.subject == "Plain")
            .unwrap();
        assert_eq!(plain.body_html, "");
        let styled = drafts
            .iter()
            .find(|draft| draft.subject == "Styled")
            .unwrap();
        assert!(styled.body_html.contains("<b>there</b>"));
        assert!(styled.body.contains("Hello there"));
    }

    #[tokio::test]
    async fn attachments_on_a_server_draft_become_local_files() {
        let harness = Harness::new();
        harness
            .server
            .write_elsewhere("g-1", &with_attachment("CAF2@mail.gmail.com"), None);
        harness.pull().await;
        let draft = only_local(&harness);
        assert_eq!(draft.mode, "new");
        let [attachment] = draft.attachments.as_slice() else {
            panic!("expected one attachment")
        };
        assert_eq!(
            (
                attachment.name.as_str(),
                attachment.mime.as_str(),
                attachment.ready
            ),
            ("notes.pdf", "application/pdf", true)
        );
        assert_eq!(
            std::fs::read(harness.root.join(&attachment.id)).unwrap(),
            b"%PDF-1"
        );
    }

    #[tokio::test]
    async fn this_devices_own_pushes_are_not_imported_back() {
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "Mine");
        harness.run_after(PAST_DELAY).await;
        assert!(!harness.pull().await);
        assert_eq!(fetches(&harness), 0);
        assert_eq!(
            harness.db().draft(&draft.id).unwrap().revision,
            draft.revision
        );
    }

    #[tokio::test]
    async fn an_edit_made_elsewhere_replaces_a_draft_with_nothing_unsent() {
        let harness = Harness::new();
        let mut draft = harness.new_draft();
        draft.follow_up_task_id = Some("task-1".into());
        draft.completes_task_id = Some("task-2".into());
        let offered = crate::correspondence::OfferedTime {
            start: "2099-12-03T18:00:00Z".into(),
            end: "2099-12-03T19:00:00Z".into(),
        };
        draft.offered_times = vec![offered.clone()];
        let draft = harness.edit(draft, "Mine");
        harness.run_after(PAST_DELAY).await;
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness.server.write_elsewhere(
            "server-1",
            &message(&message_id, "Plans", "Edited on my phone"),
            None,
        );

        assert!(harness.pull().await);
        let pulled = harness.db().draft(&draft.id).unwrap();
        assert!(pulled.body.contains("Edited on my phone"));
        assert!(
            pulled.revision > draft.revision,
            "an open composer can tell the draft changed"
        );
        assert_eq!(
            pulled.follow_up_task_id.as_deref(),
            Some("task-1"),
            "ThreeStrands-only fields survive"
        );
        assert_eq!(pulled.completes_task_id.as_deref(), Some("task-2"));
        assert_eq!(pulled.offered_times, vec![offered], "offered times survive");
        assert!(
            pulled.signature.is_none(),
            "the server copy's signature is part of its body"
        );
        assert_eq!(harness.state(&pulled), "saved");
        harness.run_after(PAST_DELAY).await;
        assert!(
            !harness
                .server
                .calls()
                .iter()
                .any(|call| call.starts_with("update")),
            "nothing to push back"
        );
    }

    #[tokio::test]
    async fn both_sides_changing_holds_the_server_version_for_the_user() {
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "One");
        harness.run_after(PAST_DELAY).await;
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness.server.write_elsewhere(
            "server-1",
            &message(&message_id, "Plans", "Edited on my phone"),
            None,
        );
        let draft = harness.edit(draft, "Edited here, offline");

        assert!(harness.pull().await);
        assert_eq!(harness.state(&draft), "conflict");
        assert!(
            harness
                .db()
                .draft(&draft.id)
                .unwrap()
                .body
                .contains("Edited here"),
            "this device's edits stay"
        );
        harness.run_after(PAST_DELAY).await;
        assert!(
            harness.server.drafts()["server-1"]
                .0
                .contains("Edited on my phone"),
            "nothing overwrites while the user decides"
        );

        let kept = harness
            .db()
            .resolve_draft_conflict(&draft.id, true)
            .unwrap();
        assert!(kept.body.contains("Edited on my phone"));
        assert!(kept.revision > draft.revision);
        assert_eq!(kept.server_draft.unwrap().state, "saved");
        harness.run_after(PAST_DELAY).await;
        assert!(!harness
            .server
            .calls()
            .iter()
            .any(|call| call.starts_with("update")));
        assert!(
            harness
                .db()
                .resolve_draft_conflict(&draft.id, true)
                .is_err(),
            "nothing left to resolve"
        );
    }

    #[tokio::test]
    async fn keeping_this_devices_version_pushes_it_over_the_other() {
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "One");
        harness.run_after(PAST_DELAY).await;
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness.server.write_elsewhere(
            "server-1",
            &message(&message_id, "Plans", "Edited on my phone"),
            None,
        );
        let draft = harness.edit(draft, "Edited here, offline");
        harness.pull().await;

        let kept = harness
            .db()
            .resolve_draft_conflict(&draft.id, false)
            .unwrap();
        assert!(kept.body.contains("Edited here"));
        assert_eq!(kept.server_draft.unwrap().state, "pending");
        harness.run_after(0).await;
        assert!(harness.server.drafts()["server-1"]
            .0
            .contains("Edited here"));
        assert_eq!(harness.state(&draft), "saved");
    }

    #[tokio::test]
    async fn a_push_checks_for_edits_made_since_the_last_pull() {
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "One");
        harness.run_after(PAST_DELAY).await;
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness.server.write_elsewhere(
            "server-1",
            &message(&message_id, "Plans", "Edited on my phone"),
            None,
        );
        let draft = harness.edit(draft, "Two");
        harness.run_after(PAST_DELAY).await;
        assert!(
            harness.server.drafts()["server-1"]
                .0
                .contains("Edited on my phone"),
            "the other edit isn't overwritten"
        );
        assert_eq!(harness.state(&draft), "conflict");
        let events = harness.events.lock().unwrap().clone();
        assert!(events.iter().any(
            |event| matches!(event, DraftEvent::Status(status) if status.status.state == "conflict")
        ));
    }

    #[tokio::test]
    async fn a_draft_deleted_elsewhere_leaves_unless_it_has_unsent_edits() {
        let harness = Harness::new();
        let kept = harness.edit(harness.new_draft(), "Settled");
        harness.run_after(PAST_DELAY).await;
        let editing = harness.edit(harness.new_draft(), "Still typing");
        harness.run_after(PAST_DELAY).await;
        let editing = harness.edit(editing, "Still typing, more");
        harness.server.drafts().clear();

        assert!(harness.pull().await);
        assert!(
            harness.db().draft(&kept.id).is_err(),
            "sent or discarded elsewhere"
        );
        assert!(
            harness.db().draft(&editing.id).is_ok(),
            "unsent edits are never dropped"
        );
        harness.run_after(0).await;
        assert!(
            harness.only_server_body().contains("Still typing, more"),
            "pushed again as a new copy"
        );
    }

    #[tokio::test]
    async fn a_copy_of_a_draft_this_device_is_sending_is_not_imported() {
        let harness = Harness::new();
        let mut draft = harness.new_draft();
        draft.to = "jane@example.com".into();
        let draft = harness.edit(draft, "Sending");
        harness.run_after(PAST_DELAY).await;
        harness
            .db()
            .queue(
                &draft.id,
                draft.revision,
                false,
                &[],
                None,
                std::path::Path::new("/unused"),
            )
            .unwrap();
        // As if this device had never learned the copy's server id.
        harness.db().forget_server_draft_link(&draft.id).unwrap();
        harness.pull().await;
        assert!(harness.db().drafts().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_copy_this_device_wrote_before_learning_its_id_is_linked_not_duplicated() {
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "One");
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness
            .server
            .write_elsewhere("g-5", &message(&message_id, "Plans", "One"), None);
        harness.run_after(PAST_DELAY).await;
        harness.pull().await;
        assert_eq!(harness.db().drafts().unwrap().len(), 1);
        assert_eq!(harness.server.drafts().len(), 1);
    }

    #[tokio::test]
    async fn one_unreadable_server_draft_does_not_stop_the_others() {
        let harness = Harness::new();
        let huge = message(
            "CAF3@mail.gmail.com",
            "Huge",
            &"x".repeat(MAX_IMPORTED_BODY_BYTES + 1),
        );
        harness.server.write_elsewhere("g-1", &huge, None);
        harness
            .server
            .write_elsewhere("g-2", &message("CAF4@mail.gmail.com", "Small", "Hi"), None);
        assert!(harness.pull().await);
        assert_eq!(only_local(&harness).subject, "Small");
    }

    #[tokio::test]
    async fn imported_bodies_at_the_limit_are_accepted() {
        let harness = Harness::new();
        let body = "x".repeat(MAX_IMPORTED_BODY_BYTES - 2);
        harness.server.write_elsewhere(
            "g-1",
            &message("CAF5@mail.gmail.com", "Exact", &body),
            None,
        );
        harness.pull().await;
        assert_eq!(only_local(&harness).subject, "Exact");
    }

    #[tokio::test]
    async fn replying_in_the_conversation_reopens_a_reply_written_elsewhere() {
        use base64::Engine;
        let harness = Harness::new();
        harness.server.write_elsewhere(
            "g-1",
            &message("CAF8@mail.gmail.com", "Re: Topic", "Half a reply"),
            Some("t-9"),
        );
        harness.pull().await;
        let imported = only_local(&harness);
        let source = serde_json::json!({"id":"source","threadId":"t-9","payload":{"mimeType":"text/plain","headers":[
            {"name":"From","value":"Other <other@example.com>"},{"name":"To","value":"you@example.com"},
            {"name":"Subject","value":"Topic"},{"name":"Message-ID","value":"<original@example.com>"}],
            "body":{"data":base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("Hello")}}});
        harness
            .db()
            .put_message_metadata("source", &source.to_string())
            .unwrap();

        let reopened = harness
            .db()
            .create_draft("reply", Some("source".into()), ACCOUNT, &[])
            .unwrap();
        assert_eq!(reopened.id, imported.id);
        assert!(reopened.body.contains("Half a reply"));
        assert_eq!(reopened.source_id.as_deref(), Some("source"));
        assert_eq!(
            harness.state(&reopened),
            "saved",
            "linking the source changes nothing on the server"
        );
        assert_eq!(harness.db().drafts().unwrap().len(), 1);
        let again = harness
            .db()
            .create_draft("reply", Some("source".into()), ACCOUNT, &[])
            .unwrap();
        assert_eq!(again.id, imported.id);
    }

    #[tokio::test]
    async fn a_copy_replaced_by_another_device_follows_rather_than_leaving() {
        // An IMAP server stores every save as a new message with a new id.
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "One");
        harness.run_after(PAST_DELAY).await;
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness.server.drafts().clear();
        harness.server.write_elsewhere(
            "server-9",
            &message(&message_id, "Plans", "Edited on the laptop"),
            None,
        );

        assert!(harness.pull().await);
        let pulled = harness
            .db()
            .draft(&draft.id)
            .expect("a replaced copy is not a deletion");
        assert!(pulled.body.contains("Edited on the laptop"));
        assert_eq!(harness.state(&pulled), "saved");
    }

    #[tokio::test]
    async fn a_push_over_a_copy_replaced_elsewhere_asks_first() {
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "One");
        harness.run_after(PAST_DELAY).await;
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness.server.drafts().clear();
        harness.server.write_elsewhere(
            "server-9",
            &message(&message_id, "Plans", "Edited on the laptop"),
            None,
        );
        let draft = harness.edit(draft, "Edited here");
        harness.run_after(PAST_DELAY).await;
        assert_eq!(harness.state(&draft), "conflict");
        assert!(harness.server.drafts()["server-9"]
            .0
            .contains("Edited on the laptop"));
        assert_eq!(harness.server.drafts().len(), 1, "no second copy");
    }

    #[tokio::test]
    async fn a_draft_discarded_here_is_not_brought_back_by_an_edit_elsewhere() {
        let harness = Harness::new();
        let draft = harness.edit(harness.new_draft(), "One");
        harness.run_after(PAST_DELAY).await;
        harness.db().discard_draft(&draft.id).unwrap();
        let message_id = format!("draft-{}@threestrands.local", draft.id);
        harness.server.write_elsewhere(
            "server-1",
            &message(&message_id, "Plans", "Edited on my phone"),
            None,
        );
        harness.pull().await;
        assert!(harness.db().drafts().unwrap().is_empty());
    }

    async fn pull_at(
        harness: &Harness,
        schedules: &mut HashMap<String, DraftPullSchedule>,
        at: i64,
        force: bool,
    ) {
        harness
            .service
            .pull_due_accounts(at, &harness.providers(), schedules, force)
            .await
            .unwrap();
    }

    fn lists(harness: &Harness) -> usize {
        harness
            .server
            .calls()
            .iter()
            .filter(|call| *call == "list")
            .count()
    }

    #[tokio::test]
    async fn pulls_run_once_per_interval_unless_asked() {
        let harness = Harness::new();
        let mut schedules = HashMap::new();
        let at = unix_millis();
        pull_at(&harness, &mut schedules, at, false).await;
        pull_at(
            &harness,
            &mut schedules,
            at + DRAFT_PULL_INTERVAL_MS - 1,
            false,
        )
        .await;
        assert_eq!(lists(&harness), 1);
        let last = at + DRAFT_PULL_INTERVAL_MS;
        pull_at(&harness, &mut schedules, last, false).await;
        assert_eq!(lists(&harness), 2);
        pull_at(
            &harness,
            &mut schedules,
            last + FOCUS_PULL_MIN_INTERVAL_MS - 1,
            true,
        )
        .await;
        assert_eq!(
            lists(&harness),
            2,
            "switching back to the window right after a pull doesn't list again"
        );
        pull_at(
            &harness,
            &mut schedules,
            last + FOCUS_PULL_MIN_INTERVAL_MS,
            true,
        )
        .await;
        assert_eq!(lists(&harness), 3, "focusing the window pulls right away");
    }

    #[tokio::test]
    async fn a_failing_listing_backs_off_and_recovers() {
        let harness = Harness::new();
        let mut schedules = HashMap::new();
        harness.server.fail_lists(3);
        // Forced throughout: the window asking doesn't cut a backoff short.
        let mut at = unix_millis();
        pull_at(&harness, &mut schedules, at, true).await;
        assert_eq!(lists(&harness), 1, "first listing fails");
        for (wait_minutes, listed) in [(2, 2), (4, 3), (5, 4)] {
            at += wait_minutes * 60_000;
            pull_at(&harness, &mut schedules, at - 1, true).await;
            assert_eq!(lists(&harness), listed - 1, "waits {wait_minutes} minutes");
            pull_at(&harness, &mut schedules, at, true).await;
            assert_eq!(lists(&harness), listed);
        }
        // The fourth listing succeeded, so the ordinary interval is back.
        pull_at(&harness, &mut schedules, at + DRAFT_PULL_INTERVAL_MS, false).await;
        assert_eq!(lists(&harness), 5);
    }

    #[test]
    fn the_backoff_doubles_up_to_five_minutes() {
        let minutes: Vec<_> = (1..=5)
            .map(|failures| draft_pull_backoff(failures) / 60_000)
            .collect();
        assert_eq!(minutes, [2, 4, 5, 5, 5]);
        assert_eq!(draft_pull_backoff(u32::MAX), MAX_DRAFT_PULL_BACKOFF_MS);
    }

    #[tokio::test]
    async fn an_account_waiting_to_be_reconnected_is_not_pulled() {
        let harness = Harness::new();
        harness
            .db()
            .mark_account_needs_reauth(ACCOUNT, "revoked")
            .unwrap();
        pull_at(&harness, &mut HashMap::new(), unix_millis(), true).await;
        assert!(harness.server.calls().is_empty());
    }
}
