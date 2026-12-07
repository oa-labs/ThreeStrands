use super::*;
use crate::correspondence::{Draft, OfferedTime, OutboxItem};
use crate::db::test_support::message;
use crate::scheduled_send::Selection;
use std::path::Path;

const ACCOUNT: &str = "me@example.com";
const OWNER: &str = "00000000-0000-4000-8000-000000000001";
/// 2030-03-17: well before the offered times, so the holds stay active.
const AT: i64 = 1_900_000_000_000;

fn db() -> Database {
    crate::test_util::fixtures::database_with_account(ACCOUNT)
}

/// A conversation with one received message, `{thread}-message`.
fn conversation(db: &Database, thread: &str) -> String {
    let mut item = message(
        &format!("{thread}-message"),
        thread,
        "2026-01-01T09:00:00Z",
        "Lunch?",
    );
    item.from = "other@example.com".into();
    item.labels = vec!["INBOX".into()];
    db.upsert_thread(ACCOUNT, &[item]).unwrap();
    format!("{ACCOUNT}:{thread}")
}

fn slot(start: &str, end: &str) -> OfferedTime {
    OfferedTime {
        start: start.into(),
        end: end.into(),
    }
}

fn lunch(day: u32) -> OfferedTime {
    slot(
        &format!("2099-12-{day:02}T17:00:00Z"),
        &format!("2099-12-{day:02}T18:00:00Z"),
    )
}

fn draft(db: &Database, to: &str, times: Vec<OfferedTime>) -> Draft {
    let mut draft = db.create_draft("new", None, ACCOUNT, &[]).unwrap();
    draft.to = to.into();
    draft.subject = "Lunch".into();
    draft.offered_times = times;
    db.save_draft(draft).unwrap()
}

/// An immediate send of a draft in `thread` (a provider thread id, or none
/// for a new message), past its undo window and ready to deliver.
fn immediate(db: &Database, thread: Option<&str>, to: &str, times: Vec<OfferedTime>) -> String {
    let mut draft = draft(db, to, times);
    draft.thread_id = thread.map(Into::into);
    let id = format!("send-{}", draft.id);
    let revision = draft.revision;
    db.insert_queued_send(
        &OutboxItem {
            id: id.clone(),
            draft,
            state: "ready".into(),
            deadline: 0,
            error: None,
            provider_id: None,
            last_attempt_at: None,
            archive_on_send: false,
            schedule: None,
            sent_copy: None,
        },
        revision,
        b"raw",
    )
    .unwrap();
    id
}

fn deliver(db: &Database, id: &str, provider_id: &str) {
    assert_eq!(db.claim_due_send(id, AT, 0, None, "").unwrap(), 1);
    db.record_send_accepted(id, provider_id, None, "", AT)
        .unwrap();
}

fn all(db: &Database) -> Vec<OfferedTimeHold> {
    db.list_offered_hold_records().unwrap()
}

/// Stan in `stan-thread` was offered the 3rd and 4th; returns his conversation.
fn offered_to_stan(db: &Database) -> String {
    let thread = conversation(db, "stan-thread");
    let id = immediate(
        db,
        Some("stan-thread"),
        "Stan Smith <stan@example.com>",
        vec![lunch(3), lunch(4)],
    );
    deliver(db, &id, "stan-sent");
    thread
}

#[test]
fn an_immediate_send_holds_each_offered_time_once_with_its_recipients() {
    let db = db();
    let thread = conversation(&db, "stan-thread");
    let id = immediate(
        &db,
        Some("stan-thread"),
        "Stan Smith <stan@example.com>, Ana <ANA@example.com>, stan@example.com",
        vec![
            OfferedTime {
                start: "2099-12-03T16:30:00Z".into(),
                end: "2099-12-03T19:00:00Z".into(),
            },
            lunch(4),
        ],
    );
    assert!(all(&db).is_empty(), "a queued message holds nothing");
    deliver(&db, &id, "provider-1");
    let holds = db.conversation_offered_holds(&thread).unwrap();
    assert_eq!(holds.len(), 2);
    let hold = &holds[0];
    assert_eq!(hold.start, "2099-12-03T16:30:00Z");
    assert_eq!(hold.end, "2099-12-03T19:00:00Z");
    assert_eq!(hold.thread_id.as_deref(), Some("stan-thread"));
    assert_eq!(hold.sent_message_id, None);
    assert_eq!(
        hold.recipients,
        vec![
            HoldRecipient {
                email: "stan@example.com".into(),
                name: Some("Stan Smith".into())
            },
            HoldRecipient {
                email: "ana@example.com".into(),
                name: Some("Ana".into())
            },
        ]
    );
    assert_eq!(hold.offered_at, "2030-03-17T17:46:40Z");
    assert_eq!(hold.expires_at, "2030-03-24T17:46:40Z", "seven days later");
    // The row is already sent: accepting it again records nothing new.
    db.record_send_accepted(&id, "provider-1", None, "", AT)
        .unwrap();
    assert_eq!(all(&db).len(), 2);
}

#[test]
fn a_scheduled_send_holds_its_times_only_when_it_leaves() {
    let db = db();
    let thread = conversation(&db, "stan-thread");
    let mut saved = draft(&db, "stan@example.com", vec![lunch(3)]);
    saved.thread_id = Some("stan-thread".into());
    db.test_connection()
        .unwrap()
        .execute(
            "UPDATE drafts SET payload=?2 WHERE id=?1",
            params![saved.id, serde_json::to_string(&saved).unwrap()],
        )
        .unwrap();
    let item = db
        .schedule_draft(
            &saved.id,
            saved.revision,
            &Selection {
                local_time: "2030-01-01T09:00".into(),
                time_zone: "UTC".into(),
                offset_seconds: None,
            },
            OWNER,
            &[crate::provider::SendingIdentity {
                address: ACCOUNT.into(),
                display_name: None,
                ..Default::default()
            }],
            None,
            Path::new("/unused"),
            1_800_000_000_000,
        )
        .unwrap();
    assert!(all(&db).is_empty(), "a scheduled message holds nothing yet");
    let revision = item.schedule.as_ref().unwrap().report.report_revision;
    assert_eq!(
        db.claim_due_send(&item.id, item.deadline, 0, Some(revision), OWNER)
            .unwrap(),
        1
    );
    db.record_send_accepted(&item.id, "provider-2", None, OWNER, item.deadline)
        .unwrap();
    let holds = db.conversation_offered_holds(&thread).unwrap();
    assert_eq!(holds.len(), 1);
    assert_eq!(holds[0].start, "2099-12-03T17:00:00Z");
}

#[test]
fn a_discarded_draft_or_failed_send_holds_nothing() {
    let db = db();
    let discarded = draft(&db, "stan@example.com", vec![lunch(3)]);
    db.discard_draft(&discarded.id).unwrap();
    let failed = immediate(&db, None, "bo@example.com", vec![lunch(5)]);
    db.fail_queued_send(&failed, "rejected", "", AT).unwrap();
    assert!(all(&db).is_empty());
}

#[test]
fn a_new_message_is_tied_to_the_conversation_its_sent_copy_lands_in() {
    let db = db();
    let id = immediate(&db, None, "ana@example.com", vec![lunch(3)]);
    deliver(&db, &id, "sent-to-ana");
    let hold = all(&db).remove(0);
    assert_eq!(hold.thread_id, None);
    assert_eq!(hold.sent_message_id.as_deref(), Some("sent-to-ana"));
    let thread = format!("{ACCOUNT}:ana-thread");
    assert!(db.conversation_offered_holds(&thread).unwrap().is_empty());
    // The sent copy arrives in its own conversation.
    let mut sent = message(
        "sent-to-ana",
        "ana-thread",
        "2030-03-17T17:46:40Z",
        "Lunch?",
    );
    sent.labels = vec!["SENT".into()];
    db.upsert_thread(ACCOUNT, &[sent]).unwrap();
    assert_eq!(db.conversation_offered_holds(&thread).unwrap().len(), 1);
    let elsewhere = db.held_slots(Some(&thread)).unwrap();
    assert!(elsewhere.is_empty(), "its own search leaves it out");
}

#[test]
fn a_hold_problem_never_fails_the_send() {
    let db = db();
    conversation(&db, "stan-thread");
    let id = immediate(&db, Some("stan-thread"), "stan@example.com", vec![lunch(3)]);
    // A payload edited outside the composer with an impossible time.
    let connection = db.test_connection().unwrap();
    let payload: String = connection
        .query_row(
            "SELECT payload FROM outbox_messages WHERE id=?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    value["offeredTimes"] = serde_json::json!([{"start": "soon", "end": "later"}]);
    connection
        .execute(
            "UPDATE outbox_messages SET payload=?2 WHERE id=?1",
            params![id, value.to_string()],
        )
        .unwrap();
    drop(connection);
    deliver(&db, &id, "provider-1");
    let state: String = db
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT state FROM outbox_messages WHERE id=?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state, "sent");
    assert!(all(&db).is_empty());
}

#[test]
fn other_conversations_see_the_hold_and_its_own_conversation_does_not() {
    let db = db();
    let stan = offered_to_stan(&db);
    let ana = conversation(&db, "ana-thread");
    let for_ana = db.held_slots(Some(&ana)).unwrap();
    assert_eq!(for_ana.len(), 2);
    assert_eq!(for_ana[0].held_by.thread_id.as_deref(), Some(stan.as_str()));
    assert_eq!(
        for_ana[0].held_by.recipients[0].name.as_deref(),
        Some("Stan Smith")
    );
    assert!(db.held_slots(Some(&stan)).unwrap().is_empty());
    assert_eq!(db.held_slots(None).unwrap().len(), 2);
}

#[test]
fn creating_an_event_from_the_conversation_releases_its_holds_and_marks_overlaps_elsewhere() {
    let db = db();
    let stan = offered_to_stan(&db);
    // Ana was offered the 3rd too, on purpose.
    let ana = conversation(&db, "ana-thread");
    let id = immediate(
        &db,
        Some("ana-thread"),
        "Ana <ana@example.com>",
        vec![lunch(3), lunch(5)],
    );
    deliver(&db, &id, "ana-sent");

    let booked = HoldConflict {
        title: "Lunch with Stan".into(),
        start: "2099-12-03T12:00:00-05:00".into(),
        end: "2099-12-03T13:00:00-05:00".into(),
    };
    let released = db
        .release_offered_holds_for_message("stan-thread-message", Some(&booked))
        .unwrap();
    assert_eq!(released.len(), 2);
    assert!(
        released
            .iter()
            .all(|hold| hold.release_reason.as_deref() == Some("booked")
                && hold.released_at.is_some())
    );
    assert!(db.conversation_offered_holds(&stan).unwrap().is_empty());
    let anas = db.conversation_offered_holds(&ana).unwrap();
    assert_eq!(anas.len(), 2, "another conversation's holds stay");
    assert_eq!(
        anas[0].conflict,
        Some(HoldConflict {
            title: "Lunch with Stan".into(),
            start: "2099-12-03T17:00:00Z".into(),
            end: "2099-12-03T18:00:00Z".into(),
        })
    );
    assert_eq!(anas[1].conflict, None, "only the overlapping time");
    // A message outside any conversation releases nothing.
    assert!(db
        .release_offered_holds_for_message("unknown", Some(&booked))
        .unwrap()
        .is_empty());
}

#[test]
fn the_user_releases_one_or_all_of_a_conversations_holds() {
    let db = db();
    let stan = offered_to_stan(&db);
    let holds = db.conversation_offered_holds(&stan).unwrap();
    let first = db
        .release_offered_holds(
            &stan,
            Some(std::slice::from_ref(&holds[0].id)),
            "manual",
            None,
        )
        .unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].release_reason.as_deref(), Some("manual"));
    assert_eq!(db.conversation_offered_holds(&stan).unwrap().len(), 1);
    assert!(db
        .release_offered_holds(&stan, None, "deleted", None)
        .is_err());
    db.release_offered_holds(&stan, None, "manual", None)
        .unwrap();
    assert!(db.conversation_offered_holds(&stan).unwrap().is_empty());
    assert!(db.held_slots(None).unwrap().is_empty());
}

#[test]
fn holds_lapse_after_seven_days_or_once_their_time_passes_and_are_pruned() {
    let db = db();
    let stan = conversation(&db, "stan-thread");
    let now = Utc::now();
    let id = immediate(
        &db,
        Some("stan-thread"),
        "stan@example.com",
        vec![
            slot(
                &hold_time(now + Duration::hours(1)),
                &hold_time(now + Duration::hours(2)),
            ),
            slot(
                &hold_time(now + Duration::days(30)),
                &hold_time(now + Duration::days(30) + Duration::hours(1)),
            ),
        ],
    );
    // Sent eight days ago: both have expired.
    let eight_days_ago = (now - Duration::days(8)).timestamp_millis();
    assert_eq!(
        db.claim_due_send(&id, eight_days_ago, 0, None, "").unwrap(),
        1
    );
    db.record_send_accepted(&id, "provider-1", None, "", eight_days_ago)
        .unwrap();
    assert_eq!(all(&db).len(), 2);
    assert!(db.conversation_offered_holds(&stan).unwrap().is_empty());
    assert!(db.held_slots(None).unwrap().is_empty());
    // Sent six days ago: the later time is still held; the one that already
    // passed is not.
    let recent = immediate(
        &db,
        Some("stan-thread"),
        "stan@example.com",
        vec![
            slot(
                &hold_time(now - Duration::hours(2)),
                &hold_time(now - Duration::hours(1)),
            ),
            slot(
                &hold_time(now + Duration::days(30)),
                &hold_time(now + Duration::days(30) + Duration::hours(1)),
            ),
        ],
    );
    let six_days_ago = (now - Duration::days(6)).timestamp_millis();
    assert_eq!(
        db.claim_due_send(&recent, six_days_ago, 0, None, "")
            .unwrap(),
        1
    );
    db.record_send_accepted(&recent, "provider-2", None, "", six_days_ago)
        .unwrap();
    assert_eq!(db.conversation_offered_holds(&stan).unwrap().len(), 1);
    assert_eq!(
        db.prune_offered_holds(now).unwrap(),
        3,
        "the lapsed ones go"
    );
    assert_eq!(db.prune_offered_holds(now + Duration::hours(2)).unwrap(), 0);
    assert_eq!(db.prune_offered_holds(now + Duration::days(2)).unwrap(), 1);
    assert!(all(&db).is_empty());
    let hold = OfferedTimeHold {
        id: "x".into(),
        account_id: ACCOUNT.into(),
        thread_id: Some("t".into()),
        sent_message_id: None,
        recipients: vec![],
        start: hold_time(now + Duration::hours(1)),
        end: hold_time(now + Duration::hours(2)),
        offered_at: hold_time(now),
        expires_at: hold_time(now + Duration::days(7)),
        released_at: None,
        release_reason: None,
        conflict: None,
    };
    assert!(hold.is_active(now));
    assert!(!hold.is_active(now + Duration::hours(2)));
    assert!(!OfferedTimeHold {
        released_at: Some(hold_time(now)),
        ..hold.clone()
    }
    .is_active(now));
    assert!(!hold.is_active(now + Duration::days(7)));
}

fn sync_into(peer: &Database, source: &Database) {
    let touched = peer
        .merge_replica_state(&source.load_replica_state().unwrap())
        .unwrap();
    peer.materialize_touched_entities(&touched).unwrap();
}

#[test]
fn holds_and_their_releases_replicate_without_the_message() {
    let source = db();
    source.set_beta_features_enabled(true).unwrap();
    let peer = db();
    peer.set_beta_features_enabled(true).unwrap();
    let stan = offered_to_stan(&source);
    conversation(&peer, "stan-thread");
    let ana = conversation(&peer, "ana-thread");
    let hold = all(&source).remove(0);
    assert!(source
        .entity_recorded(EntityType::OfferedTimeHold, &hold.id)
        .unwrap());
    let payload = serde_json::to_string(&serde_json::json!({"hold": hold})).unwrap();
    assert!(!payload.contains("Lunch"), "no subject or body");
    sync_into(&peer, &source);
    assert_eq!(all(&peer), all(&source));
    assert_eq!(peer.held_slots(Some(&ana)).unwrap().len(), 2);

    // A release on the source reaches the peer; a conflict the peer marked
    // concurrently is kept with it.
    let mut marked = all(&peer).remove(0);
    marked.conflict = Some(HoldConflict {
        title: "Dentist".into(),
        start: marked.start.clone(),
        end: marked.end.clone(),
    });
    peer.with_transaction(|tx| store(tx, &marked, false))
        .unwrap();
    source
        .release_offered_holds(&stan, None, "manual", None)
        .unwrap();
    sync_into(&peer, &source);
    let merged = all(&peer);
    assert!(merged.iter().all(|hold| hold.released_at.is_some()));
    assert_eq!(merged[0].conflict.as_ref().unwrap().title, "Dentist");
    assert!(peer.held_slots(None).unwrap().is_empty());

    // An older pulled copy without the release can't bring a hold back.
    let mut stale = all(&source).remove(0);
    stale.released_at = None;
    stale.release_reason = None;
    peer.upsert_synced_offered_hold(&stale).unwrap();
    assert!(all(&peer)[0].released_at.is_some());

    // Pruning removes it everywhere.
    source
        .prune_offered_holds(Utc::now() + Duration::days(36_500))
        .unwrap();
    sync_into(&peer, &source);
    assert!(all(&peer).is_empty());
}

#[test]
fn holds_made_while_sync_is_off_are_published_when_it_resumes() {
    let source = db();
    let peer = db();
    peer.set_beta_features_enabled(true).unwrap();
    offered_to_stan(&source);
    let hold = all(&source).remove(0);
    assert!(!source
        .entity_recorded(EntityType::OfferedTimeHold, &hold.id)
        .unwrap());
    source.set_beta_features_enabled(true).unwrap();
    source.publish_dirty_offered_holds().unwrap();
    sync_into(&peer, &source);
    assert_eq!(all(&peer).len(), 2);
}

#[test]
fn a_pulled_hold_is_validated_against_its_identity_and_contract() {
    let db = db();
    offered_to_stan(&db);
    let hold = all(&db).remove(0);
    let mut mismatch = serde_json::json!({"hold": hold});
    assert!(db
        .materialize_entity(EntityType::OfferedTimeHold, "other", Some(&mismatch), false)
        .is_err());
    mismatch["hold"]["body"] = serde_json::json!("private");
    assert!(db
        .materialize_entity(
            EntityType::OfferedTimeHold,
            &hold.id,
            Some(&mismatch),
            false
        )
        .is_err());
    let mut backwards = hold.clone();
    std::mem::swap(&mut backwards.start, &mut backwards.end);
    assert!(db.upsert_synced_offered_hold(&backwards).is_err());
    let mut bad_time = hold;
    bad_time.expires_at = "next week".into();
    assert!(db.upsert_synced_offered_hold(&bad_time).is_err());
}
