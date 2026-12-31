use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Mutex as StdMutex,
};

use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

use super::*;

#[tokio::test]
async fn database_blocking_returns_an_error_after_runtime_shutdown() {
    let database = Arc::new(Database::open_memory());
    let stopped = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let handle = stopped.handle().clone();
    stopped.shutdown_background();
    let _runtime = handle.enter();
    let result = database_blocking(&database, |_| Ok(())).await;
    assert!(matches!(result, Err(DatabaseError::TaskCancelled)));
}

use crate::{
    mime::{MimeBody, MimeHeader, MimePart, RawMessage},
    provider::{SyncBatch, ThreadPage},
};

fn offline_service() -> SyncService {
    let credential = crate::auth::OAuthCredential::in_memory_for_test(
        "http://127.0.0.1:9/token",
        crate::auth::Tokens {
            access_token: "token".into(),
            refresh_token: Some("refresh".into()),
            expires_at: u64::MAX,
        },
    );
    SyncService::new(
        Arc::new(Database::open_memory()),
        AccountAuth::Gmail(credential),
    )
}

#[tokio::test(start_paused = true)]
async fn a_staggered_account_starts_after_its_delay() {
    let service = offline_service();
    let started = tokio::time::Instant::now();
    service
        .wait_for_staggered_start(Duration::from_secs(3))
        .await;
    assert_eq!(started.elapsed(), Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn prioritizing_an_account_ends_its_startup_wait_early() {
    let service = offline_service();
    let waiting = service.clone();
    let start = tokio::spawn(async move {
        waiting
            .wait_for_staggered_start(Duration::from_secs(60))
            .await;
    });
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!start.is_finished());

    service.prioritize();
    tokio::time::timeout(Duration::from_millis(1), start)
        .await
        .expect("the account starts as soon as it is prioritized")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn prioritizing_before_the_wait_begins_is_not_lost() {
    let service = offline_service();
    service.prioritize();
    let started = tokio::time::Instant::now();
    service
        .wait_for_staggered_start(Duration::from_secs(60))
        .await;
    assert_eq!(started.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn only_one_account_runs_background_backfill_at_a_time() {
    let activity = SyncActivity::default();
    let first = activity.background_slot().await;

    let waiting = activity.clone();
    let second = tokio::spawn(async move { waiting.background_slot().await });
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(!second.is_finished(), "a second account must wait its turn");

    drop(first);
    let second = tokio::time::timeout(Duration::from_secs(1), second)
        .await
        .expect("the next account starts once the slot frees")
        .unwrap();
    drop(second);
}

#[tokio::test(start_paused = true)]
async fn background_backfill_waits_for_user_initiated_work() {
    let activity = SyncActivity::default();
    let user = activity.user_work();
    let other_user = activity.user_work();

    let waiting = activity.clone();
    let backfill = tokio::spawn(async move { waiting.background_slot().await });
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(!backfill.is_finished(), "backfill yields to the user");

    drop(user);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(
        !backfill.is_finished(),
        "every user action must finish first"
    );

    drop(other_user);
    let _slot = tokio::time::timeout(Duration::from_secs(1), backfill)
        .await
        .expect("backfill resumes once the user is idle")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn backfill_that_took_the_slot_gives_way_to_user_work_that_arrived_meanwhile() {
    let activity = SyncActivity::default();
    let held = activity.background_slot().await;

    let waiting = activity.clone();
    let backfill = tokio::spawn(async move { waiting.background_slot().await });
    tokio::task::yield_now().await;
    // The user acts while backfill is still queued for the slot.
    let user = activity.user_work();
    drop(held);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(!backfill.is_finished());

    drop(user);
    let _slot = tokio::time::timeout(Duration::from_secs(1), backfill)
        .await
        .expect("backfill resumes after the user finishes")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_manual_refresh_counts_as_user_work_until_it_finishes() {
    let service = offline_service();
    let activity = service.activity.clone();
    assert!(
        tokio::time::timeout(Duration::from_secs(1), activity.wait_for_user_idle())
            .await
            .is_ok()
    );

    // An empty query returns early; the guard must still drop afterwards.
    let _ = service.backfill_search("  ").await;
    let _ = service.sync_if_stale().await;
    assert!(
        tokio::time::timeout(Duration::from_secs(1), activity.wait_for_user_idle())
            .await
            .is_ok()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn retirement_waits_for_started_blocking_mail_work() {
    let service = offline_service();
    let (started, entered) = tokio::sync::oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let async_thread = std::thread::current().id();
    let run = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .exclusive(mail_work::run(move || {
                    started.send(std::thread::current().id()).unwrap();
                    // Bounded even if the test fails before releasing this job.
                    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(())
                }))
                .await
        }
    });
    assert_ne!(entered.await.unwrap(), async_thread);

    let retire = service.retire();
    tokio::pin!(retire);
    assert!(
        std::future::poll_fn(|cx| {
            std::task::Poll::Ready(retire.as_mut().poll(cx).is_pending())
        })
        .await
    );
    // Retirement cancels the caller, but the worker still owns the gate.
    assert!(run.await.unwrap().is_none());
    assert!(service.gate.try_lock().is_err());

    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), retire)
        .await
        .unwrap();
    assert!(service.gate.try_lock().is_ok());
}

#[tokio::test]
async fn retiring_an_account_drops_a_run_in_flight_on_another_clone_before_it_writes() {
    let service = offline_service();
    let foreground = service.clone();
    let writes = Arc::new(AtomicUsize::new(0));
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (provider_tx, provider_rx) = tokio::sync::oneshot::channel::<()>();
    let run = tokio::spawn({
        let writes = Arc::clone(&writes);
        async move {
            foreground
                .exclusive(async {
                    entered_tx.send(()).unwrap();
                    // Waiting on the provider, then writing what it returned.
                    let _ = provider_rx.await;
                    writes.fetch_add(1, Ordering::SeqCst);
                })
                .await
        }
    });
    entered_rx.await.unwrap();

    tokio::time::timeout(Duration::from_secs(5), service.retire())
        .await
        .expect("retire waits only for the run to stop");
    let _ = provider_tx.send(());
    assert_eq!(run.await.unwrap(), None);
    assert_eq!(writes.load(Ordering::SeqCst), 0);

    // Later runs on any clone don't start.
    let later = service
        .clone()
        .exclusive(async { writes.fetch_add(1, Ordering::SeqCst) })
        .await;
    assert_eq!(later, None);
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    let error = service.sync().await.unwrap_err();
    assert!(error.contains(ACCOUNT_REMOVED), "{error}");
}

#[tokio::test]
async fn overlapping_refreshes_share_one_result_and_survive_the_first_caller_closing() {
    let service = offline_service();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
    let first = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .share_inbox_check(false, async {
                    started_tx.send(()).unwrap();
                    finish_rx.await.unwrap();
                    Err(ProviderError::RetryableServer("busy".into()))
                })
                .await
        }
    });
    started_rx.await.unwrap();

    use futures::FutureExt;
    let must_join = || async {
        panic!("an overlapping request must join");
    };
    let mut refresh = Box::pin(service.share_inbox_check(false, must_join()));
    let mut catch_up = Box::pin(service.share_inbox_check(true, must_join()));
    assert!(refresh.as_mut().now_or_never().is_none());
    assert!(catch_up.as_mut().now_or_never().is_none());
    first.abort();
    finish_tx.send(()).unwrap();
    for result in [refresh.await, catch_up.await] {
        assert!(
            matches!(result, Err(ProviderError::RetryableServer(message)) if message == "busy")
        );
    }
    assert!(service
        .share_inbox_check(false, async { Ok(true) })
        .await
        .unwrap());
}

#[tokio::test]
async fn inbox_request_interrupts_folder_io_and_can_use_the_sync_gate_immediately() {
    let service = offline_service();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let folders = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .run_interruptible_folders(async {
                    started_tx.send(()).unwrap();
                    std::future::pending::<()>().await
                })
                .await
        }
    });
    started_rx.await.unwrap();

    let inbox = {
        let foreground = service.clone();
        service.share_inbox_check(false, async move {
            Ok(foreground.exclusive(async { true }).await.unwrap())
        })
    };
    assert!(tokio::time::timeout(Duration::from_secs(1), inbox)
        .await
        .unwrap()
        .unwrap());
    assert!(folders.await.unwrap().is_none());
    assert!(matches!(
        service.run_interruptible_folders(async { 7 }).await,
        Some(Ok(7))
    ));
}

#[tokio::test]
async fn a_failed_removal_resumes_sync_for_the_account() {
    let service = offline_service();
    service.retire().await;
    service.resume();
    assert_eq!(service.clone().exclusive(async { 7 }).await, Some(7));
}

type ModifyCall = (Vec<String>, Vec<String>, Vec<String>);

struct ContractProvider {
    invalidate_stale_cursor: AtomicBool,
    full_lists: AtomicUsize,
    thread_fetches: AtomicUsize,
    modifies: AtomicUsize,
    message_modifies: StdMutex<Vec<ModifyCall>>,
    fail_mutation: bool,
    permanently_fail_mutation: bool,
    reauth_mutation: bool,
    /// Return `InvalidOperation` from every mutation entry point — exactly
    /// what the IMAP provider's phase-2 `MailMutate` stubs do. Used by the
    /// mutation-queue regression test that pins the engine's handling of a
    /// provider that cannot mutate.
    invalid_operation_mutation: bool,
    /// Return `OperationRefused` (an uncoded IMAP `NO`) from every mutation.
    refused_mutation: bool,
    /// Return `TransientTransport` from every mutation (or only when `thread_id` matches).
    transient_mutation_thread: Option<String>,
    thread_messages: Option<Vec<RawMessage>>,
    /// `Some` makes the provider track label changes; `None` leaves the
    /// trait default (untracked, like Gmail).
    tracked_labels: Option<AtomicBool>,
    /// Scripted raw RFC 5322 bytes by message id (the `format=raw`
    /// stand-in), plus how many times they were fetched.
    raw_messages: StdMutex<std::collections::HashMap<String, Vec<u8>>>,
    raw_fetches: AtomicUsize,
}

impl ContractProvider {
    fn normal() -> Self {
        Self {
            invalidate_stale_cursor: AtomicBool::new(false),
            full_lists: AtomicUsize::new(0),
            thread_fetches: AtomicUsize::new(0),
            modifies: AtomicUsize::new(0),
            message_modifies: StdMutex::new(vec![]),
            fail_mutation: false,
            permanently_fail_mutation: false,
            reauth_mutation: false,
            invalid_operation_mutation: false,
            refused_mutation: false,
            transient_mutation_thread: None,
            thread_messages: None,
            tracked_labels: None,
            raw_messages: StdMutex::new(std::collections::HashMap::new()),
            raw_fetches: AtomicUsize::new(0),
        }
    }

    fn message() -> RawMessage {
        RawMessage {
            id: "message-1".into(),
            thread_id: "gmail-thread".into(),
            label_ids: vec!["INBOX".into(), "UNREAD".into()],
            snippet: "provider snippet".into(),
            internal_date: "1700000000000".into(),
            payload: MimePart {
                mime_type: "text/plain".into(),
                headers: vec![
                    MimeHeader {
                        name: "Subject".into(),
                        value: "Provider subject".into(),
                    },
                    MimeHeader {
                        name: "From".into(),
                        value: "sender@example.com".into(),
                    },
                ],
                body: MimeBody {
                    data: Some(URL_SAFE_NO_PAD.encode("provider body")),
                    ..Default::default()
                },
                ..Default::default()
            },
            smime_unwrapped: false,
            decode_body_charset: false,
        }
    }
}

#[async_trait]
impl MailSync for ContractProvider {
    fn take_labels_changed(&self) -> Option<bool> {
        self.tracked_labels
            .as_ref()
            .map(|flag| flag.swap(false, Ordering::SeqCst))
    }

    async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
        Ok(SyncCursor::new("current"))
    }

    async fn list_inbox(&self, page: Option<&str>) -> ProviderResult<ThreadPage> {
        assert!(page.is_none());
        self.full_lists.fetch_add(1, Ordering::SeqCst);
        Ok(ThreadPage {
            thread_ids: vec!["gmail-thread".into()],
            next: None,
        })
    }

    async fn search(&self, query: &str, page: Option<&str>) -> ProviderResult<ThreadPage> {
        assert_eq!(query, "126");
        assert!(page.is_none());
        Ok(ThreadPage {
            thread_ids: vec!["gmail-thread".into()],
            next: None,
        })
    }

    async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
        self.thread_fetches.fetch_add(1, Ordering::SeqCst);
        // Anything besides the one thread this fake Gmail actually
        // knows about — e.g. `Database::open_memory()`'s local-only
        // demo/welcome thread — isn't real Gmail mail, so a real
        // history/inbox reconciliation would 404 on it, same as here.
        if id != "gmail-thread" {
            return Err(ProviderError::NotFound);
        }
        Ok(self
            .thread_messages
            .clone()
            .unwrap_or_else(|| vec![Self::message()]))
    }

    async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        if cursor.as_str() == "stale" && self.invalidate_stale_cursor.swap(false, Ordering::SeqCst)
        {
            return Err(ProviderError::InvalidCursor);
        }
        Ok(SyncBatch {
            changed_threads: vec![],
            cursor: SyncCursor::new("current"),
            more: false,
        })
    }
}

#[async_trait]
impl MailFetch for ContractProvider {
    async fn fetch_message(&self, id: &str) -> ProviderResult<RawMessage> {
        self.thread_messages
            .as_ref()
            .and_then(|messages| messages.iter().find(|message| message.id == id).cloned())
            .ok_or(ProviderError::NotFound)
    }

    async fn attachment_bytes(&self, _message: &str, _handle: &str) -> ProviderResult<Vec<u8>> {
        Err(ProviderError::NotFound)
    }

    async fn raw_message(&self, id: &str) -> ProviderResult<Vec<u8>> {
        self.raw_fetches.fetch_add(1, Ordering::SeqCst);
        self.raw_messages
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or(ProviderError::NotFound)
    }
}

/// An inert `MailFetch` for sync fakes that never serve raw bytes:
/// sync only reaches for them behind an opaque-S/MIME payload, which
/// these fakes never produce.
macro_rules! inert_mail_fetch {
    ($ty:ty) => {
        #[async_trait]
        impl MailFetch for $ty {
            async fn fetch_message(&self, _id: &str) -> ProviderResult<RawMessage> {
                Err(ProviderError::NotFound)
            }

            async fn attachment_bytes(
                &self,
                _message: &str,
                _handle: &str,
            ) -> ProviderResult<Vec<u8>> {
                Err(ProviderError::NotFound)
            }

            async fn raw_message(&self, _id: &str) -> ProviderResult<Vec<u8>> {
                Err(ProviderError::NotFound)
            }
        }
    };
}

inert_mail_fetch!(PagedProvider);
inert_mail_fetch!(EndlessPagesProvider);
inert_mail_fetch!(ReconcileProvider);
inert_mail_fetch!(SentBackfillProvider);

#[async_trait]
impl MailMutate for ContractProvider {
    async fn modify_thread(
        &self,
        id: &str,
        _add: &[String],
        _remove: &[String],
    ) -> ProviderResult<()> {
        self.modifies.fetch_add(1, Ordering::SeqCst);
        if self.permanently_fail_mutation {
            Err(ProviderError::PermanentClientRejection(
                "invalid label".into(),
            ))
        } else if self.invalid_operation_mutation {
            Err(ProviderError::InvalidOperation(
                "mutations not supported until phase 3".into(),
            ))
        } else if self.refused_mutation {
            Err(ProviderError::OperationRefused(
                "System Error (Failure)".into(),
            ))
        } else if self.transient_mutation_thread.as_deref() == Some(id) {
            Err(ProviderError::TransientTransport(
                "The server did not preserve the requested message labels".into(),
            ))
        } else if self.reauth_mutation {
            Err(ProviderError::ReauthenticationRequired(
                "invalid_grant".into(),
            ))
        } else if self.fail_mutation {
            Err(ProviderError::RetryableServer("rate limited".into()))
        } else {
            Ok(())
        }
    }

    async fn modify_messages(
        &self,
        ids: &[String],
        add: &[String],
        remove: &[String],
    ) -> ProviderResult<()> {
        self.modifies.fetch_add(1, Ordering::SeqCst);
        self.message_modifies
            .lock()
            .unwrap()
            .push((ids.to_vec(), add.to_vec(), remove.to_vec()));
        if self.permanently_fail_mutation {
            Err(ProviderError::PermanentClientRejection(
                "invalid label".into(),
            ))
        } else if self.invalid_operation_mutation {
            Err(ProviderError::InvalidOperation(
                "mutations not supported until phase 3".into(),
            ))
        } else if self.refused_mutation {
            Err(ProviderError::OperationRefused(
                "System Error (Failure)".into(),
            ))
        } else if self.reauth_mutation {
            Err(ProviderError::ReauthenticationRequired(
                "persistent 401".into(),
            ))
        } else if self.fail_mutation {
            Err(ProviderError::RetryableServer("rate limited".into()))
        } else {
            Ok(())
        }
    }

    async fn list_labels(&self) -> ProviderResult<Vec<Label>> {
        Ok(vec![])
    }

    async fn create_label(&self, _name: &str) -> ProviderResult<Label> {
        unreachable!()
    }

    async fn update_label(&self, _id: &str, _name: &str) -> ProviderResult<Label> {
        unreachable!()
    }

    async fn delete_label(&self, _id: &str) -> ProviderResult<()> {
        unreachable!()
    }
}

type RecordedActivity = Arc<StdMutex<Vec<(String, bool)>>>;

fn recording_activity() -> (SyncActivity, RecordedActivity) {
    let events = Arc::new(StdMutex::new(Vec::new()));
    let recorded = Arc::clone(&events);
    let activity = SyncActivity::with_listener(move |account_id, active| {
        recorded
            .lock()
            .unwrap()
            .push((account_id.to_string(), active));
    });
    (activity, events)
}

#[test]
fn sync_activity_reports_each_accounts_first_start_and_last_finish() {
    let (activity, events) = recording_activity();

    let first = activity.begin("a@example.com");
    let overlapping = activity.begin("a@example.com");
    let other = activity.begin("b@example.com");
    assert_eq!(
        activity.active_accounts(),
        ["a@example.com", "b@example.com"]
    );

    drop(first);
    assert_eq!(
        activity.active_accounts(),
        ["a@example.com", "b@example.com"]
    );
    drop(other);
    drop(overlapping);
    assert!(activity.active_accounts().is_empty());

    assert_eq!(
        *events.lock().unwrap(),
        [
            ("a@example.com".to_string(), true),
            ("b@example.com".to_string(), true),
            ("b@example.com".to_string(), false),
            ("a@example.com".to_string(), false),
        ]
    );
}

#[tokio::test]
async fn due_snooze_checks_provider_trash_and_empty_evidence_before_returning() {
    for evidence in ["TRASH", "empty", "safe"] {
        let database = Arc::new(Database::open_memory());
        database.adopt_account("work@example.com").unwrap();
        let initial = ContractProvider::normal();
        sync_with(&database, "work@example.com", &initial)
            .await
            .unwrap();
        let id = "work@example.com:gmail-thread".to_string();
        let mut record = database
            .snooze_threads(&[id.clone()], "2099-01-01T09:00:00Z")
            .unwrap()
            .remove(0);
        record.until = "2000-01-01T09:00:00Z".into();
        database.upsert_synced_snooze(&record).unwrap();
        let mut message = ContractProvider::message();
        if evidence == "TRASH" {
            message.label_ids = vec!["TRASH".into()];
        }
        let provider = ContractProvider {
            thread_messages: Some(if evidence == "empty" {
                vec![]
            } else {
                vec![message]
            }),
            ..ContractProvider::normal()
        };
        let result = sync_with(&database, "work@example.com", &provider).await;
        let saved = database
            .list_snooze_records(Some("work@example.com"))
            .unwrap()
            .remove(0);
        if evidence == "empty" {
            assert!(result.is_err());
            assert_eq!(saved.state, "active");
            assert!(database.get_thread(&id).unwrap().thread.archived);
        } else {
            result.unwrap();
            assert_eq!(
                saved.state,
                if evidence == "TRASH" {
                    "cancelled"
                } else {
                    "returned"
                }
            );
            assert_eq!(
                database.get_thread(&id).unwrap().thread.archived,
                evidence == "TRASH"
            );
        }
        assert_eq!(
            provider.modifies.load(Ordering::SeqCst),
            if evidence == "safe" { 2 } else { 1 }
        );
    }
}

#[tokio::test]
async fn a_sync_reports_activity_while_it_runs_and_a_retired_account_reports_none() {
    let credential = crate::auth::OAuthCredential::in_memory_for_test(
        "http://127.0.0.1:9/token",
        crate::auth::Tokens {
            access_token: "token".into(),
            refresh_token: Some("refresh".into()),
            expires_at: u64::MAX,
        },
    );
    let database = Arc::new(Database::open_memory());
    let (activity, events) = recording_activity();
    let service = SyncService::new(Arc::clone(&database), AccountAuth::Gmail(credential))
        .with_activity(activity.clone());
    let account_id = service.account_id();
    // A paused account syncs without contacting the provider.
    database.adopt_account(&account_id).unwrap();
    database
        .mark_account_needs_reauth(&account_id, "revoked")
        .unwrap();

    service.sync().await.unwrap();
    assert_eq!(
        *events.lock().unwrap(),
        [(account_id.clone(), true), (account_id.clone(), false)]
    );
    assert!(activity.active_accounts().is_empty());

    service.retire().await;
    events.lock().unwrap().clear();
    assert!(service.sync().await.is_err());
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_undisturbed_wait_sleeps_out_the_backed_off_delay() {
    let started = tokio::time::Instant::now();

    let delay = wait_for_next_poll(
        &watch::Sender::new(false),
        &watch::Sender::new(false),
        &Notify::new(),
        true,
        MAX_POLL_INTERVAL,
        Duration::ZERO,
    )
    .await;

    assert_eq!(delay, MAX_POLL_INTERVAL);
    assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
}

#[tokio::test(start_paused = true)]
async fn foregrounding_does_not_shorten_a_failed_polls_backoff() {
    let foreground = Arc::new(watch::Sender::new(false));
    let started = tokio::time::Instant::now();
    let waiter = tokio::spawn({
        let foreground = foreground.clone();
        async move {
            wait_for_next_poll(
                &foreground,
                &watch::Sender::new(false),
                &Notify::new(),
                false,
                MAX_POLL_INTERVAL,
                Duration::ZERO,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_secs(60)).await;
    foreground.send_replace(true);
    assert_eq!(waiter.await.unwrap(), MAX_POLL_INTERVAL);
    assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
}

#[tokio::test]
async fn a_catch_up_leaves_a_rate_limited_account_alone_until_its_backoff_ends() {
    let service = offline_service();
    let account = service.account_id();
    // A paused account syncs without contacting the provider, so an
    // attempt shows only as the recorded attempt time.
    service.database.adopt_account(&account).unwrap();
    service
        .database
        .mark_account_needs_reauth(&account, "revoked")
        .unwrap();
    let attempted = || service.last_attempt.lock().unwrap().is_some();

    let refused: ProviderResult<()> = Err(ProviderError::RetryableServer(
        "403 Forbidden: Quota exceeded".into(),
    ));
    service.record_backoff(&refused, Instant::now());
    service.sync_if_stale().await.unwrap();
    assert!(
        !attempted(),
        "returning to the window doesn't ask a rate-limited server again"
    );

    // The backoff has run out.
    service.record_backoff(&refused, Instant::now() - MAX_POLL_INTERVAL);
    service.sync_if_stale().await.unwrap();
    assert!(attempted());
}

#[test]
fn only_a_refused_sync_backs_off_catch_ups() {
    let service = offline_service();
    let now = Instant::now();
    service.record_backoff(
        &ProviderResult::<()>::Err(ProviderError::RetryableServer("503".into())),
        now,
    );
    assert!(service.backing_off(now + MAX_POLL_INTERVAL - Duration::from_secs(1)));
    assert!(!service.backing_off(now + MAX_POLL_INTERVAL));
    service.record_backoff(&ProviderResult::<()>::Ok(()), now);
    assert!(!service.backing_off(now));
    service.record_backoff(
        &ProviderResult::<()>::Err(ProviderError::TransientTransport("offline".into())),
        now,
    );
    assert!(!service.backing_off(now));
}

#[test]
fn a_throttled_folder_round_extends_the_backoff_and_never_clears_one() {
    let service = offline_service();
    let now = Instant::now();
    let busy = ProviderError::RetryableServer("[LIMIT] slow down".into());
    service.extend_backoff(&busy, now);
    assert!(service.backing_off(now + MAX_POLL_INTERVAL - Duration::from_secs(1)));
    assert!(!service.backing_off(now + MAX_POLL_INTERVAL));
    // Other failures neither start nor clear a backoff.
    service.extend_backoff(&ProviderError::TransientTransport("offline".into()), now);
    service.extend_backoff(&ProviderError::InvalidOperation("bad".into()), now);
    assert!(service.backing_off(now));
    // An earlier throttle never shortens a later one.
    service.extend_backoff(&busy, now - Duration::from_secs(100));
    assert!(service.backing_off(now + MAX_POLL_INTERVAL - Duration::from_secs(1)));
    // A later one lengthens it.
    let later = now + Duration::from_secs(100);
    service.extend_backoff(&busy, later);
    assert!(service.backing_off(later + MAX_POLL_INTERVAL - Duration::from_secs(1)));
    // Without any throttle, other errors leave it unset.
    let fresh = offline_service();
    fresh.extend_backoff(&ProviderError::TransientTransport("x".into()), now);
    assert!(!fresh.backing_off(now));
}

#[test]
fn polling_backoff_uses_structured_rate_limit_classification() {
    assert_eq!(
        next_poll_delay(
            MIN_POLL_INTERVAL,
            0,
            Err(ProviderError::RetryableServer("rate limited".into())),
            false,
            false
        ),
        MAX_POLL_INTERVAL
    );
    assert_eq!(
        next_poll_delay(
            MIN_POLL_INTERVAL,
            0,
            Err(ProviderError::Other(
                "display text happens to mention rate limit".into(),
            )),
            false,
            false
        ),
        POLL_FAILURE_RETRY_INTERVAL
    );
}

#[test]
fn active_mail_keeps_thirty_second_checks_and_background_mail_backs_off() {
    let status = || SyncStatus {
        state: "idle",
        last_successful_sync: None,
        cursor: None,
        pending_mutations: 0,
        failed_mutations: vec![],
        quarantined_messages: vec![],
        error: None,
        fetch_errors: vec![],
    };
    for interval in [MIN_POLL_INTERVAL, ACTIVE_POLL_INTERVAL, MAX_POLL_INTERVAL] {
        assert_eq!(
            next_poll_delay(interval, 0, Ok(status()), true, false),
            ACTIVE_POLL_INTERVAL
        );
    }
    let mut interval = ACTIVE_POLL_INTERVAL;
    for expected in [60, 120, 240, 300, 300] {
        interval = next_poll_delay(interval, 0, Ok(status()), false, false);
        assert_eq!(interval, Duration::from_secs(expected));
    }
    // Focus must not bypass failure backoff or delay queued outgoing changes.
    assert_eq!(
        next_poll_delay(
            MIN_POLL_INTERVAL,
            0,
            Err(ProviderError::RetryableServer("limited".into())),
            true,
            false
        ),
        MAX_POLL_INTERVAL
    );
    assert_eq!(
        next_poll_delay(
            MIN_POLL_INTERVAL,
            0,
            Err(ProviderError::TransientTransport("offline".into())),
            true,
            false
        ),
        POLL_FAILURE_RETRY_INTERVAL
    );
    assert_eq!(
        next_poll_delay(MAX_POLL_INTERVAL, 1, Ok(status()), true, false),
        MIN_POLL_INTERVAL
    );
    // Progress (draining mutations) or newly queued mutations keep the fast
    // 15s cadence, whereas stuck mutations (pending count unchanged) fall back
    // to normal foreground/background backoff instead of polling every 15s.
    let status_with_pending = |pending_mutations| SyncStatus {
        pending_mutations,
        ..status()
    };
    assert_eq!(
        next_poll_delay(
            MAX_POLL_INTERVAL,
            0,
            Ok(status_with_pending(2)),
            true,
            false
        ),
        MIN_POLL_INTERVAL
    );
    assert_eq!(
        next_poll_delay(
            MIN_POLL_INTERVAL,
            3,
            Ok(status_with_pending(2)),
            false,
            false
        ),
        MIN_POLL_INTERVAL
    );
    assert_eq!(
        next_poll_delay(
            MIN_POLL_INTERVAL,
            2,
            Ok(status_with_pending(2)),
            true,
            false
        ),
        ACTIVE_POLL_INTERVAL
    );
    assert_eq!(
        next_poll_delay(
            ACTIVE_POLL_INTERVAL,
            2,
            Ok(status_with_pending(2)),
            false,
            false
        ),
        Duration::from_secs(60)
    );
}

#[tokio::test(start_paused = true)]
async fn foregrounding_shortens_a_backed_off_wait_and_backgrounding_preserves_it() {
    let foreground = Arc::new(watch::Sender::new(false));
    let started = tokio::time::Instant::now();
    let waiter = tokio::spawn({
        let foreground = foreground.clone();
        async move {
            wait_for_next_poll(
                &foreground,
                &watch::Sender::new(false),
                &Notify::new(),
                true,
                MAX_POLL_INTERVAL,
                Duration::ZERO,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_secs(60)).await;
    foreground.send_replace(true);
    assert_eq!(waiter.await.unwrap(), ACTIVE_POLL_INTERVAL);
    assert_eq!(started.elapsed(), Duration::from_secs(90));

    let foreground = Arc::new(watch::Sender::new(true));
    let started = tokio::time::Instant::now();
    let waiter = tokio::spawn({
        let foreground = foreground.clone();
        async move {
            wait_for_next_poll(
                &foreground,
                &watch::Sender::new(false),
                &Notify::new(),
                true,
                ACTIVE_POLL_INTERVAL,
                Duration::ZERO,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    foreground.send_replace(false);
    assert_eq!(waiter.await.unwrap(), ACTIVE_POLL_INTERVAL);
    assert_eq!(started.elapsed(), ACTIVE_POLL_INTERVAL);
}

fn idle_status(pending_mutations: i64) -> SyncStatus {
    SyncStatus {
        state: "idle",
        last_successful_sync: None,
        cursor: None,
        pending_mutations,
        failed_mutations: vec![],
        quarantined_messages: vec![],
        error: None,
        fetch_errors: vec![],
    }
}

#[test]
fn a_connected_idle_watch_stretches_the_fallback_poll_in_either_focus_state() {
    for foreground in [true, false] {
        for current in [MIN_POLL_INTERVAL, ACTIVE_POLL_INTERVAL, MAX_POLL_INTERVAL] {
            assert_eq!(
                next_poll_delay(current, 0, Ok(idle_status(0)), foreground, true),
                IDLE_FALLBACK_POLL_INTERVAL
            );
        }
        // Stuck mutations (count unchanged) still get the idle fallback.
        assert_eq!(
            next_poll_delay(
                ACTIVE_POLL_INTERVAL,
                2,
                Ok(idle_status(2)),
                foreground,
                true
            ),
            IDLE_FALLBACK_POLL_INTERVAL
        );
        // Pending mutations that progressed keep the fast cadence.
        assert_eq!(
            next_poll_delay(
                IDLE_FALLBACK_POLL_INTERVAL,
                3,
                Ok(idle_status(2)),
                foreground,
                true
            ),
            MIN_POLL_INTERVAL
        );
        // Errors are unaffected by IDLE.
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                0,
                Err(ProviderError::RetryableServer("busy".into())),
                foreground,
                true
            ),
            MAX_POLL_INTERVAL
        );
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                0,
                Err(ProviderError::TransientTransport("offline".into())),
                foreground,
                true
            ),
            POLL_FAILURE_RETRY_INTERVAL
        );
    }
    // Without IDLE the cadence is unchanged.
    assert_eq!(
        next_poll_delay(MIN_POLL_INTERVAL, 0, Ok(idle_status(0)), true, false),
        ACTIVE_POLL_INTERVAL
    );
}

#[tokio::test(start_paused = true)]
async fn losing_idle_pulls_a_long_fallback_wait_in_to_the_normal_cadence() {
    let idle = Arc::new(watch::Sender::new(true));
    let started = tokio::time::Instant::now();
    let waiter = tokio::spawn({
        let idle = idle.clone();
        async move {
            wait_for_next_poll(
                &watch::Sender::new(false),
                &idle,
                &Notify::new(),
                true,
                IDLE_FALLBACK_POLL_INTERVAL,
                Duration::ZERO,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_secs(60)).await;
    idle.send_replace(false);
    assert_eq!(waiter.await.unwrap(), ACTIVE_POLL_INTERVAL);
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(60) + ACTIVE_POLL_INTERVAL
    );
}

#[tokio::test(start_paused = true)]
async fn losing_idle_does_not_bypass_a_failed_polls_backoff() {
    let idle = Arc::new(watch::Sender::new(true));
    let started = tokio::time::Instant::now();
    let waiter = tokio::spawn({
        let idle = idle.clone();
        async move {
            wait_for_next_poll(
                &watch::Sender::new(false),
                &idle,
                &Notify::new(),
                false,
                MAX_POLL_INTERVAL,
                Duration::ZERO,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_secs(10)).await;
    idle.send_replace(false);
    assert_eq!(waiter.await.unwrap(), MAX_POLL_INTERVAL);
    assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
}

#[tokio::test(start_paused = true)]
async fn foregrounding_while_idle_is_connected_keeps_the_long_fallback_wait() {
    let foreground = Arc::new(watch::Sender::new(false));
    let started = tokio::time::Instant::now();
    let waiter = tokio::spawn({
        let foreground = foreground.clone();
        async move {
            wait_for_next_poll(
                &foreground,
                &watch::Sender::new(true),
                &Notify::new(),
                true,
                IDLE_FALLBACK_POLL_INTERVAL,
                Duration::ZERO,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    foreground.send_replace(true);
    assert_eq!(waiter.await.unwrap(), IDLE_FALLBACK_POLL_INTERVAL);
    assert_eq!(started.elapsed(), IDLE_FALLBACK_POLL_INTERVAL);
}

#[test]
fn folder_polling_slows_only_in_the_steady_state() {
    assert_eq!(imap_folder_delay(true, false, 0), IMAP_FOLDER_POLL_INTERVAL);
    assert_eq!(
        imap_folder_delay(false, false, 0),
        IMAP_BACKGROUND_FOLDER_INTERVAL
    );
    assert_eq!(
        imap_folder_delay(true, true, 0),
        IMAP_STEADY_FOLDER_POLL_INTERVAL
    );
    assert_eq!(
        imap_folder_delay(false, true, 0),
        IMAP_STEADY_BACKGROUND_FOLDER_INTERVAL
    );
    assert!(IMAP_STEADY_FOLDER_POLL_INTERVAL > IMAP_FOLDER_POLL_INTERVAL);
    assert!(IMAP_STEADY_BACKGROUND_FOLDER_INTERVAL > IMAP_BACKGROUND_FOLDER_INTERVAL);
}

#[test]
fn folder_failures_double_the_delay_up_to_the_cap() {
    let secs = Duration::from_secs;
    // Foreground: 30s base -> 60, 120, 240, 480, then 900 (cap, exact at
    // 30 * 2^5 = 960 > 900).
    for (failures, expected) in [(1, 60), (2, 120), (3, 240), (4, 480), (5, 900), (6, 900)] {
        assert_eq!(imap_folder_delay(true, false, failures), secs(expected));
    }
    // Background: 120s base -> 240, 480, then 900 (960 is over the cap).
    for (failures, expected) in [(1, 240), (2, 480), (3, 900), (4, 900)] {
        assert_eq!(imap_folder_delay(false, false, failures), secs(expected));
    }
    // The steady flag does not matter once failing.
    assert_eq!(
        imap_folder_delay(true, true, 1),
        imap_folder_delay(true, false, 1)
    );
    // Exactly at the cap: 15 minutes is reachable and not exceeded.
    assert_eq!(IMAP_FOLDER_MAX_FAILURE_DELAY, secs(900));
    // Far past the cap, including counts that would overflow a shift.
    for failures in [20, 21, 31, 32, 33, 64, 1000, u32::MAX] {
        for foreground in [true, false] {
            assert_eq!(
                imap_folder_delay(foreground, false, failures),
                IMAP_FOLDER_MAX_FAILURE_DELAY
            );
        }
    }
    // Delay never shrinks as failures accumulate.
    let mut previous = Duration::ZERO;
    for failures in 0..40 {
        let delay = imap_folder_delay(true, false, failures);
        assert!(delay >= previous);
        previous = delay;
    }
}

#[tokio::test]
async fn the_notification_watch_marks_idle_active_only_while_established() {
    let idle = Arc::new(watch::Sender::new(false));
    let changed = Arc::new(Notify::new());
    let hints = Arc::new(AtomicU64::new(0));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn({
        let (idle, changed, hints) = (idle.clone(), changed.clone(), hints.clone());
        async move {
            watch_with_idle_flag(&idle, &changed, &hints, |watch| async move {
                watch.idle_started();
                let _ = ready_tx.send(());
                let _ = release_rx.await;
                Err(ProviderError::TransientTransport("disconnected".into()))
            })
            .await
        }
    });
    ready_rx.await.unwrap();
    assert!(*idle.borrow(), "idle_started marks the watch established");
    assert_eq!(hints.load(Ordering::Relaxed), 1, "and asks for a catch-up");
    changed.notified().await;
    release_tx.send(()).unwrap();
    assert!(task.await.unwrap().is_err());
    assert!(!*idle.borrow(), "an ended watch clears the flag");

    // Cancellation clears it too.
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn({
        let (idle, changed, hints) = (idle.clone(), changed.clone(), hints.clone());
        async move {
            watch_with_idle_flag(&idle, &changed, &hints, |watch| async move {
                watch.idle_started();
                let _ = ready_tx.send(());
                std::future::pending().await
            })
            .await
        }
    });
    ready_rx.await.unwrap();
    assert!(*idle.borrow());
    task.abort();
    let _ = task.await;
    assert!(!*idle.borrow());
}

#[tokio::test(start_paused = true)]
async fn inbox_notifications_coalesce_and_wake_a_backed_off_background_poll() {
    let changes = Arc::new(Notify::new());
    let started = tokio::time::Instant::now();
    let waiter = tokio::spawn({
        let changes = changes.clone();
        async move {
            wait_for_next_poll(
                &watch::Sender::new(false),
                &watch::Sender::new(false),
                &changes,
                true,
                MAX_POLL_INTERVAL,
                Duration::ZERO,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_secs(60)).await;
    for _ in 0..20 {
        changes.notify_one();
    }
    assert_eq!(waiter.await.unwrap(), MAX_POLL_INTERVAL);
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(60) + MAIL_CHANGE_DEBOUNCE
    );
}

#[tokio::test(start_paused = true)]
async fn inbox_notifications_do_not_bypass_a_failed_polls_retry_backoff() {
    let changes = Notify::new();
    changes.notify_one();
    let started = tokio::time::Instant::now();
    wait_for_next_poll(
        &watch::Sender::new(true),
        &watch::Sender::new(false),
        &changes,
        false,
        MAX_POLL_INTERVAL,
        Duration::ZERO,
    )
    .await;
    assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
}

#[tokio::test(start_paused = true)]
async fn a_failed_removal_resumes_background_polling_without_replacing_the_task() {
    let service = offline_service();
    let account = service.account_id();
    service.database.adopt_account(&account).unwrap();
    // A paused credential avoids network calls while exercising the real loops.
    service
        .database
        .mark_account_needs_reauth(&account, "paused")
        .unwrap();
    let task = tokio::spawn(service.clone().polling_loop(true));
    tokio::time::sleep(Duration::from_secs(31)).await;
    let before = service
        .last_attempt
        .lock()
        .unwrap()
        .expect("first check ran");
    service.retire().await;
    tokio::time::sleep(MAX_POLL_INTERVAL).await;
    assert_eq!(*service.last_attempt.lock().unwrap(), Some(before));
    assert!(!task.is_finished());
    service.resume();
    tokio::time::sleep(Duration::from_secs(31)).await;
    assert_ne!(*service.last_attempt.lock().unwrap(), Some(before));
    task.abort();
    let _ = task.await;
}

#[tokio::test]
async fn foreground_changes_are_shared_and_repeated_focus_does_not_restart_polling() {
    let service = offline_service();
    let mut foreground = service.foreground.subscribe();
    service.clone().set_foreground(true);
    foreground.changed().await.unwrap();
    assert!(*foreground.borrow_and_update());
    service.set_foreground(true);
    assert!(!foreground.has_changed().unwrap());
    service.set_foreground(false);
    assert!(foreground.has_changed().unwrap());
    assert!(!*foreground.borrow());
}

#[tokio::test(start_paused = true)]
async fn notification_watch_reconnects_with_bounded_backoff_and_stops_when_dropped() {
    let attempts = Arc::new(StdMutex::new(Vec::new()));
    let started = tokio::time::Instant::now();
    let task = tokio::spawn({
        let attempts = attempts.clone();
        async move {
            retry_mail_watch(
                || {
                    attempts.lock().unwrap().push(started.elapsed().as_secs());
                    async { Err(ProviderError::TransientTransport("disconnected".into())) }
                },
                |_| {},
            )
            .await;
        }
    });
    tokio::time::sleep(Duration::from_secs(766)).await;
    assert_eq!(*attempts.lock().unwrap(), [0, 15, 45, 105, 225, 465, 765]);
    task.abort();
    let _ = task.await;
    tokio::time::sleep(MAX_POLL_INTERVAL).await;
    assert_eq!(attempts.lock().unwrap().len(), 7);
}

#[tokio::test]
async fn sync_reports_whether_local_mail_changed() {
    let database = Arc::new(Database::open_memory());
    let provider = ContractProvider::normal();

    // No cursor yet: the full sync rebuilds the local snapshot.
    assert!(sync_with(&database, "default", &provider).await.unwrap());
    // The follow-up incremental poll finds no changed threads.
    assert!(!sync_with(&database, "default", &provider).await.unwrap());
}

#[test]
fn labels_are_refreshed_when_changed_or_when_the_provider_does_not_track_them() {
    let labelled = |tracked: Option<bool>| {
        let heard = Arc::new(StdMutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let service = offline_service()
            .with_labels_listener(move |account| sink.lock().unwrap().push(account.to_string()));
        let provider = ContractProvider {
            tracked_labels: tracked.map(AtomicBool::new),
            ..ContractProvider::normal()
        };
        service.notify_labels_if_changed(&provider);
        // Taking cleared the flag, so a second sync with no edit is quiet.
        let first = heard.lock().unwrap().len();
        service.notify_labels_if_changed(&provider);
        let second = heard.lock().unwrap().len();
        (first, second)
    };
    assert_eq!(labelled(Some(true)), (1, 1));
    assert_eq!(labelled(Some(false)), (0, 0));
    // Untracked providers keep the refresh-after-every-sync behavior.
    assert_eq!(labelled(None), (1, 2));
}

#[test]
fn the_fallback_view_flags_cover_every_mailbox() {
    let all = crate::db::MailViewFlags::all();
    assert!(all.inbox && all.sent && all.trash && all.all_mail && all.snoozed);
}

#[test]
fn polls_notify_the_ui_only_when_something_changed() {
    assert!(!mail_changed(false, 0, 0));
    assert!(mail_changed(true, 0, 0));
    assert!(mail_changed(false, 0, 1));
}

#[tokio::test]
async fn provider_contract_imports_and_advances_cursor() {
    let database = Arc::new(Database::open_memory());
    let provider = ContractProvider::normal();
    sync_with(&database, "default", &provider).await.unwrap();
    assert_eq!(
        database.cursor("default").unwrap().as_deref(),
        Some("current")
    );
    assert_eq!(provider.full_lists.load(Ordering::SeqCst), 1);
    assert_eq!(
        database.list_threads(None).unwrap()[0].id,
        "default:gmail-thread"
    );
}

/// A provider that reports changes across two pages and, like Gmail,
/// names its newest position on every page — including the first.
struct PagedProvider {
    polls: StdMutex<Vec<String>>,
}

#[async_trait]
impl MailSync for PagedProvider {
    async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
        unreachable!()
    }

    async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
        unreachable!()
    }

    async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
        let mut message = ContractProvider::message();
        message.id = id.into();
        message.thread_id = id.into();
        Ok(vec![message])
    }

    async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        self.polls.lock().unwrap().push(cursor.as_str().into());
        Ok(match cursor.as_str() {
            // First page: more to come, so the position carries a token
            // alongside the newest history id.
            "start" => SyncBatch {
                changed_threads: vec!["gmail-thread".into()],
                cursor: SyncCursor::new("newest page-2"),
                more: true,
            },
            // Final page: a page-free cursor, safe to persist.
            _ => SyncBatch {
                changed_threads: vec!["gmail-thread".into()],
                cursor: SyncCursor::new("newest"),
                more: false,
            },
        })
    }
}

#[tokio::test]
async fn a_multi_page_poll_persists_only_the_cursor_from_its_final_page() {
    let database = Arc::new(Database::open_memory());
    let provider = PagedProvider {
        polls: StdMutex::new(Vec::new()),
    };
    incremental_sync(&database, "default", &provider, &SyncCursor::new("start"))
        .await
        .unwrap();

    // The second request resumes from the first page's position rather
    // than restarting, and the persisted cursor is the page-free one.
    assert_eq!(
        *provider.polls.lock().unwrap(),
        vec!["start".to_string(), "newest page-2".to_string()]
    );
    assert_eq!(
        database.cursor("default").unwrap().as_deref(),
        Some("newest"),
        "persisting a mid-round cursor would skip the pages not yet read"
    );
}

/// A provider whose change listing always reports another page, either
/// repeating the position it was asked for or minting a new one forever.
struct EndlessPagesProvider {
    repeat_position: bool,
    polls: AtomicUsize,
}

#[async_trait]
impl MailSync for EndlessPagesProvider {
    async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
        unreachable!()
    }

    async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
        unreachable!()
    }

    async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
        unreachable!("an unfinished round must not ingest anything")
    }

    async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        let poll = self.polls.fetch_add(1, Ordering::SeqCst);
        Ok(SyncBatch {
            changed_threads: vec!["gmail-thread".into()],
            cursor: if self.repeat_position {
                cursor.clone()
            } else {
                SyncCursor::new(format!("start page-{poll}"))
            },
            more: true,
        })
    }
}

#[tokio::test]
async fn a_poll_page_that_does_not_advance_requests_a_full_resync() {
    let database = Arc::new(Database::open_memory());
    let provider = EndlessPagesProvider {
        repeat_position: true,
        polls: AtomicUsize::new(0),
    };

    let result = incremental_sync(&database, "default", &provider, &SyncCursor::new("start")).await;

    assert!(matches!(result, Err(ProviderError::InvalidCursor)));
    assert_eq!(provider.polls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_incremental_round_that_never_ends_is_bounded() {
    let database = Arc::new(Database::open_memory());
    let provider = EndlessPagesProvider {
        repeat_position: false,
        polls: AtomicUsize::new(0),
    };

    let result = incremental_sync(&database, "default", &provider, &SyncCursor::new("start")).await;

    assert!(matches!(result, Err(ProviderError::InvalidCursor)));
    assert_eq!(
        provider.polls.load(Ordering::SeqCst),
        MAX_INCREMENTAL_SYNC_PAGES
    );
}

#[tokio::test]
async fn remote_search_ingests_only_missing_archived_matches() {
    let database = Arc::new(Database::open_memory());
    let mut archived = ContractProvider::message();
    archived.label_ids.clear();
    archived.snippet = "Historical reference 126".into();
    archived.payload.body.data = Some(URL_SAFE_NO_PAD.encode("Historical reference 126"));
    let provider = ContractProvider {
        thread_messages: Some(vec![archived]),
        ..ContractProvider::normal()
    };

    search_and_ingest_missing(&database, "default", &provider, "126", 200)
        .await
        .unwrap();
    let report = search_and_ingest_missing(&database, "default", &provider, "126", 200)
        .await
        .unwrap();
    // A Gmail-shaped provider inherits the default report path: always
    // Complete, byte-identical ingest behaviour (its scan limit stays
    // unreported). No branching on provider kind was needed.
    assert_eq!(report.status, crate::provider::SearchReportStatus::Complete);
    assert_eq!(report.unsynced_mailboxes, 0);
    assert_eq!(report.skipped_over_cap, 0);

    let matches = database
        .search_threads(
            &crate::models::SearchThreadsRequest {
                query: "126".into(),
                limit: None,
                offset: None,
                include_archived: Some(true),
            },
            Some("default"),
        )
        .unwrap();
    assert_eq!(matches.len(), 1);
    assert!(matches[0].archived);
    assert_eq!(provider.thread_fetches.load(Ordering::SeqCst), 1);
}

/// Phase 5 run 5: a provider error during the backfill search still
/// propagates as `Err` from `search_and_ingest_missing` (the command then
/// surfaces the existing "unavailable" state), never a silent `Complete`.
#[tokio::test]
async fn a_search_error_propagates_from_the_backfill_path() {
    use crate::provider::{MailSync, ProviderError, ProviderResult, SyncBatch, ThreadPage};

    struct FailingSearch;

    inert_mail_fetch!(FailingSearch);

    #[async_trait::async_trait]
    impl MailSync for FailingSearch {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }
        async fn poll(&self, _cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
            unreachable!()
        }
        async fn list_inbox(&self, _page: Option<&str>) -> ProviderResult<ThreadPage> {
            unreachable!()
        }
        async fn fetch_thread(&self, _id: &str) -> ProviderResult<Vec<RawMessage>> {
            unreachable!()
        }
        async fn search(&self, _query: &str, _page: Option<&str>) -> ProviderResult<ThreadPage> {
            Err(ProviderError::TransientTransport("offline".into()))
        }
    }

    let database = Arc::new(Database::open_memory());
    let got = search_and_ingest_missing(&database, "default", &FailingSearch, "126", 200).await;
    assert!(matches!(got, Err(ProviderError::TransientTransport(_))));
}

#[tokio::test]
async fn malformed_message_is_quarantined_without_blocking_cursor_or_thread() {
    let database = Arc::new(Database::open_memory());
    let valid = ContractProvider::message();
    let mut malformed = valid.clone();
    malformed.id = "malformed-message".into();
    malformed.payload.body.data = Some("*** invalid base64 ***".into());
    let provider = ContractProvider {
        thread_messages: Some(vec![valid, malformed]),
        ..ContractProvider::normal()
    };

    sync_with(&database, "default", &provider).await.unwrap();

    assert_eq!(
        database.cursor("default").unwrap().as_deref(),
        Some("current")
    );
    assert_eq!(database.list_threads(None).unwrap().len(), 1);
    let status = database.sync_status("default").unwrap();
    assert_eq!(status.quarantined_messages.len(), 1);
    assert_eq!(
        status.quarantined_messages[0].message_id,
        "malformed-message"
    );
    assert!(status.quarantined_messages[0]
        .error
        .contains("Invalid Gmail base64url body"));

    database.dismiss_sync_problems().unwrap();
    assert!(database
        .sync_status("default")
        .unwrap()
        .quarantined_messages
        .is_empty());
    assert_eq!(database.list_threads(None).unwrap().len(), 1);
}

#[tokio::test]
async fn successful_reingestion_clears_a_message_quarantine() {
    let database = Arc::new(Database::open_memory());
    let mut malformed = ContractProvider::message();
    malformed.payload.body.data = Some("*** invalid base64 ***".into());
    let malformed_provider = ContractProvider {
        thread_messages: Some(vec![malformed]),
        ..ContractProvider::normal()
    };
    ingest_threads(
        &database,
        "default",
        &malformed_provider,
        vec!["gmail-thread".into()],
    )
    .await
    .unwrap();
    assert_eq!(
        database
            .sync_status("default")
            .unwrap()
            .quarantined_messages
            .len(),
        1
    );

    ingest_threads(
        &database,
        "default",
        &ContractProvider::normal(),
        vec!["gmail-thread".into()],
    )
    .await
    .unwrap();
    assert!(database
        .sync_status("default")
        .unwrap()
        .quarantined_messages
        .is_empty());
}

#[tokio::test]
async fn unsent_drafts_never_become_conversation_messages() {
    let database = Arc::new(Database::open_memory());
    let sent = ContractProvider::message();
    let mut draft = ContractProvider::message();
    draft.id = "draft-message".into();
    draft.label_ids = vec!["DRAFT".into()];
    let conversation = |database: &Database| {
        database
            .list_threads(None)
            .unwrap()
            .into_iter()
            .find(|thread| thread.provider_thread_id == sent.thread_id)
    };
    let provider = ContractProvider {
        thread_messages: Some(vec![sent.clone(), draft.clone()]),
        ..ContractProvider::normal()
    };
    ingest_threads(
        &database,
        "default",
        &provider,
        vec![sent.thread_id.clone()],
    )
    .await
    .unwrap();
    let detail = database
        .get_thread(&conversation(&database).unwrap().id)
        .unwrap();
    assert_eq!(
        detail
            .messages
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        [sent.id.as_str()]
    );

    // A conversation holding only a draft is not a conversation.
    let draft_only = ContractProvider {
        thread_messages: Some(vec![draft]),
        ..ContractProvider::normal()
    };
    ingest_threads(
        &database,
        "default",
        &draft_only,
        vec![sent.thread_id.clone()],
    )
    .await
    .unwrap();
    assert!(conversation(&database).is_none());
}

const OPAQUE_RSA: &[u8] = include_bytes!("../../../smime/src/fixtures/opaque-rsa.eml");

/// A Gmail `format=full` copy of an opaque-signed message: the root is
/// the `.p7m` blob and the readable content only exists inside it.
fn gmail_opaque_message() -> RawMessage {
    RawMessage {
        id: "opaque-1".into(),
        thread_id: "gmail-thread".into(),
        label_ids: vec!["INBOX".into(), "UNREAD".into()],
        snippet: "provider snippet".into(),
        internal_date: "1700000000000".into(),
        smime_unwrapped: false,
        decode_body_charset: false,
        payload: MimePart {
            mime_type: "application/pkcs7-mime".into(),
            filename: "smime.p7m".into(),
            headers: vec![
                MimeHeader {
                    name: "From".into(),
                    value: "Alice Example <alice@example.com>".into(),
                },
                MimeHeader {
                    name: "To".into(),
                    value: "Bob <bob@example.com>".into(),
                },
                MimeHeader {
                    name: "Subject".into(),
                    value: "Opaque S/MIME fixture".into(),
                },
                MimeHeader {
                    name: "Content-Type".into(),
                    value: "application/pkcs7-mime; smime-type=signed-data; name=\"smime.p7m\""
                        .into(),
                },
            ],
            body: MimeBody {
                data: Some(URL_SAFE_NO_PAD.encode("opaque-blob")),
                ..Default::default()
            },
            ..Default::default()
        },
    }
}

fn ingested_body_text(database: &Database) -> String {
    let conversation = database
        .list_threads(None)
        .unwrap()
        .into_iter()
        .find(|thread| thread.provider_thread_id == "gmail-thread")
        .expect("thread ingested");
    let detail = database.get_thread(&conversation.id).unwrap();
    detail.messages[0].body_text.clone()
}

#[tokio::test]
async fn opaque_signed_gmail_message_is_unwrapped_once_and_never_raw_fetched_twice() {
    let database = Arc::new(Database::open_memory());
    let mut provider = ContractProvider::normal();
    provider.thread_messages = Some(vec![gmail_opaque_message()]);
    provider
        .raw_messages
        .lock()
        .unwrap()
        .insert("opaque-1".into(), OPAQUE_RSA.to_vec());

    ingest_threads(&database, "default", &provider, vec!["gmail-thread".into()])
        .await
        .unwrap();
    assert_eq!(provider.raw_fetches.load(Ordering::SeqCst), 1);
    let body = ingested_body_text(&database);
    assert!(body.contains("Opaque plain body."), "{body}");

    let stored: RawMessage = serde_json::from_str(
        &database
            .message_metadata("opaque-1")
            .unwrap()
            .expect("stored metadata"),
    )
    .unwrap();
    assert!(stored.smime_unwrapped);
    assert_eq!(stored.thread_id, "gmail-thread");
    assert_eq!(stored.snippet, "provider snippet");
    assert_eq!(stored.internal_date, "1700000000000");
    assert_eq!(
        stored.label_ids,
        vec!["INBOX".to_string(), "UNREAD".to_string()]
    );

    // Re-ingesting the same format=full thread keeps the stored
    // unwrapped payload instead of raw-fetching a second time.
    ingest_threads(&database, "default", &provider, vec!["gmail-thread".into()])
        .await
        .unwrap();
    assert_eq!(
        provider.raw_fetches.load(Ordering::SeqCst),
        1,
        "never raw-fetch twice for the same message"
    );
    let body = ingested_body_text(&database);
    assert!(body.contains("Opaque plain body."), "{body}");
}

#[tokio::test]
async fn opaque_unwrap_failure_keeps_the_provider_copy() {
    let database = Arc::new(Database::open_memory());
    let mut provider = ContractProvider::normal();
    provider.thread_messages = Some(vec![gmail_opaque_message()]);
    provider.raw_messages.lock().unwrap().insert(
        "opaque-1".into(),
        b"From: Alice <alice@example.com>\r\nContent-Type: application/pkcs7-mime; smime-type=signed-data\r\nContent-Transfer-Encoding: base64\r\n\r\n!!!not-a-cms-blob!!!\r\n".to_vec(),
    );

    ingest_threads(&database, "default", &provider, vec!["gmail-thread".into()])
        .await
        .unwrap();
    assert_eq!(provider.raw_fetches.load(Ordering::SeqCst), 1);
    let stored: RawMessage = serde_json::from_str(
        &database
            .message_metadata("opaque-1")
            .unwrap()
            .expect("stored metadata"),
    )
    .unwrap();
    assert!(!stored.smime_unwrapped);
    assert_eq!(stored.payload.mime_type, "application/pkcs7-mime");
    assert_eq!(stored.payload.filename, "smime.p7m");
}

fn dated_message(id: &str, received_millis: u64) -> crate::mime::RawMessage {
    let mut message = ContractProvider::message();
    message.id = id.into();
    message.internal_date = received_millis.to_string();
    message
}

#[test]
fn thread_message_limit_keeps_the_newest_and_sets_aside_the_oldest() {
    let messages: Vec<_> = (0..=MAX_THREAD_MESSAGES)
        .map(|index| dated_message(&format!("message-{index}"), 1_000 + index as u64))
        .collect();

    let (normalized, quarantined) = normalize_thread(&messages);

    assert_eq!(normalized.len(), MAX_THREAD_MESSAGES);
    assert_eq!(normalized.first().unwrap().id, "message-1");
    assert_eq!(
        normalized.last().unwrap().id,
        format!("message-{MAX_THREAD_MESSAGES}")
    );
    assert_eq!(quarantined.len(), 1);
    assert_eq!(quarantined[0].0, "message-0");
    assert!(quarantined[0]
        .1
        .contains(&format!("more than {MAX_THREAD_MESSAGES} messages")));
}

#[test]
fn normalized_thread_size_keeps_the_newest_messages_that_fit() {
    // Three ~10 MB messages, delivered out of order: only the newest fits.
    let large = |id: &str, received: u64| {
        let mut message = dated_message(id, received);
        message.snippet = "a".repeat(5 * 1024 * 1024);
        message
    };
    let messages = [
        large("middle", 2_000),
        large("newest", 3_000),
        large("oldest", 1_000),
    ];

    let (normalized, quarantined) = normalize_thread(&messages);

    assert_eq!(
        normalized.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["newest"]
    );
    let set_aside: Vec<_> = quarantined.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(set_aside, ["middle", "oldest"]);
    assert!(quarantined
        .iter()
        .all(|(_, error)| error.contains("larger than 16 MB")));
}

#[test]
fn a_small_older_message_still_fits_after_a_large_one_is_set_aside() {
    // Two ~9 MB messages and a small one: the newer large one fits, the
    // older large one does not, and the small oldest one still does.
    let mut huge = dated_message("huge", 2_000);
    huge.snippet = "a".repeat(9 * 512 * 1024);
    let mut newest = huge.clone();
    newest.id = "newest".into();
    newest.internal_date = "3000".into();
    let small = dated_message("small", 1_000);

    let (normalized, quarantined) = normalize_thread(&[small, huge, newest]);

    // Kept messages stay in conversation order.
    assert_eq!(
        normalized.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["small", "newest"]
    );
    assert_eq!(
        quarantined
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["huge"]
    );
}

#[test]
fn messages_without_a_receive_time_fall_back_to_provider_order() {
    let messages: Vec<_> = (0..=MAX_THREAD_MESSAGES)
        .map(|index| {
            let mut message = dated_message(&format!("message-{index}"), 0);
            message.internal_date = String::new();
            message
        })
        .collect();

    let (_, quarantined) = normalize_thread(&messages);

    assert_eq!(
        quarantined
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["message-0"]
    );
}

#[tokio::test]
async fn invalid_history_cursor_recovers_with_full_resync() {
    let database = Arc::new(Database::open_memory());
    database.finish_sync("default", "stale").unwrap();
    let provider = ContractProvider {
        invalidate_stale_cursor: AtomicBool::new(true),
        ..ContractProvider::normal()
    };
    sync_with(&database, "default", &provider).await.unwrap();
    assert_eq!(provider.full_lists.load(Ordering::SeqCst), 1);
    assert_eq!(
        database.cursor("default").unwrap().as_deref(),
        Some("current")
    );
}

#[tokio::test]
async fn rate_limit_leaves_claimed_mutation_durable_for_retry() {
    let database = Arc::new(Database::open_memory());
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider {
        fail_mutation: true,
        ..ContractProvider::normal()
    };
    assert!(matches!(
        sync_with(&database, "default", &provider).await,
        Err(ProviderError::RetryableServer(_))
    ));
    assert_eq!(
        database.sync_status("default").unwrap().pending_mutations,
        1
    );
    assert!(
        database.claim_mutations("default", 10).unwrap().is_empty(),
        "a retry must not be claimable before its persisted next_attempt_at"
    );
}

#[tokio::test]
async fn permanent_auth_failure_marks_account_and_pauses_queued_work() {
    let database = Arc::new(Database::open_memory());
    database.adopt_account("work@example.com").unwrap();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider {
        reauth_mutation: true,
        ..ContractProvider::normal()
    };

    assert!(matches!(
        sync_with(&database, "work@example.com", &provider).await,
        Err(ProviderError::ReauthenticationRequired(_))
    ));
    assert_eq!(
        database
            .get_account("work@example.com")
            .unwrap()
            .unwrap()
            .status,
        "needs_reauth"
    );
    assert_eq!(
        database
            .sync_status("work@example.com")
            .unwrap()
            .pending_mutations,
        1
    );
    let attempts = provider.modifies.load(Ordering::SeqCst);
    sync_with(&database, "work@example.com", &provider)
        .await
        .unwrap();
    assert_eq!(
        provider.modifies.load(Ordering::SeqCst),
        attempts,
        "paused accounts must not retry provider work"
    );
    assert!(database
        .claim_mutations("work@example.com", 10)
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn transient_token_failure_keeps_account_connected_and_retryable() {
    let database = Arc::new(Database::open_memory());
    database.adopt_account("work@example.com").unwrap();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    struct TransientAuthProvider;
    inert_mail_fetch!(TransientAuthProvider);
    #[async_trait]
    impl MailSync for TransientAuthProvider {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }
        async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
            unreachable!()
        }
        async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
            unreachable!()
        }
        async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
            unreachable!()
        }
    }

    #[async_trait]
    impl MailMutate for TransientAuthProvider {
        async fn modify_thread(&self, _: &str, _: &[String], _: &[String]) -> ProviderResult<()> {
            Err(ProviderError::Authentication(
                "token endpoint unavailable".into(),
            ))
        }
        async fn modify_messages(
            &self,
            _: &[String],
            _: &[String],
            _: &[String],
        ) -> ProviderResult<()> {
            Err(ProviderError::Authentication(
                "token endpoint unavailable".into(),
            ))
        }
        async fn list_labels(&self) -> ProviderResult<Vec<Label>> {
            unreachable!()
        }
        async fn create_label(&self, _: &str) -> ProviderResult<Label> {
            unreachable!()
        }
        async fn update_label(&self, _: &str, _: &str) -> ProviderResult<Label> {
            unreachable!()
        }
        async fn delete_label(&self, _: &str) -> ProviderResult<()> {
            unreachable!()
        }
    }

    assert!(matches!(
        sync_with(&database, "work@example.com", &TransientAuthProvider).await,
        Err(ProviderError::Authentication(_))
    ));
    assert_eq!(
        database
            .get_account("work@example.com")
            .unwrap()
            .unwrap()
            .status,
        "connected"
    );
    assert_eq!(
        database
            .sync_status("work@example.com")
            .unwrap()
            .pending_mutations,
        1
    );
}

#[tokio::test]
async fn permanent_mutation_failure_is_exposed_by_sync_status() {
    let database = Arc::new(Database::open_memory());
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider {
        permanently_fail_mutation: true,
        ..ContractProvider::normal()
    };

    sync_with(&database, "default", &provider).await.unwrap();

    let status = database.sync_status("default").unwrap();
    assert_eq!(status.pending_mutations, 0);
    assert_eq!(status.failed_mutations.len(), 1);
    assert_eq!(status.failed_mutations[0].kind, "archive");
    assert!(status.failed_mutations[0].error.contains("invalid label"));
}

// Waiting for the database writer must not stall the async worker: with
// the writer held by another OS thread, an unrelated task on a
// single-threaded runtime keeps running while a flush waits.
#[tokio::test(flavor = "current_thread")]
async fn flushing_waits_for_the_writer_without_blocking_the_async_worker() {
    let database = Arc::new(Database::open_memory());
    let (acquired, acquired_rx) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let holder = {
        let database = database.clone();
        std::thread::spawn(move || database.test_hold_writer(acquired, release_rx))
    };
    acquired_rx.recv().unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        let _ = release.send(());
    });

    let ticks = Arc::new(AtomicUsize::new(0));
    let provider = ContractProvider::normal();
    let flush = async {
        let result = flush_pending_with(&database, "default", &provider).await;
        (result, ticks.load(Ordering::SeqCst))
    };
    let ticker = async {
        for _ in 0..5 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            ticks.fetch_add(1, Ordering::SeqCst);
        }
    };
    let ((result, ticks_when_flushed), ()) = tokio::join!(flush, ticker);

    result.unwrap();
    assert_eq!(
        ticks_when_flushed, 5,
        "the unrelated task ran while the flush waited on the writer"
    );
    holder.join().unwrap();
    releaser.join().unwrap();
}

fn imap_service(
    email: &str,
) -> (
    Arc<Database>,
    SyncService,
    crate::auth::ImapCredential,
    Arc<crate::auth::tests_support::FakeImapKeychain>,
) {
    let database = Arc::new(Database::open_memory());
    database.adopt_account(email).unwrap();
    let fake = Arc::new(crate::auth::tests_support::FakeImapKeychain::default());
    let credential = crate::auth::ImapCredential::with_fake_keychain(email, fake.clone());
    let service = SyncService::new(database.clone(), AccountAuth::Imap(credential.clone()));
    (database, service, credential, fake)
}

fn account_status(database: &Database, email: &str) -> String {
    database
        .list_accounts()
        .unwrap()
        .into_iter()
        .find(|account| account.email == email)
        .unwrap()
        .status
}

#[tokio::test]
async fn a_missing_imap_password_asks_the_user_to_reconnect() {
    let (database, service, credential, _fake) = imap_service("gone@example.com");
    assert!(!credential.available());
    service.report_unavailable_password(&credential).await;

    assert_eq!(
        account_status(&database, "gone@example.com"),
        "needs_reauth"
    );
    let status = database.sync_status("gone@example.com").unwrap();
    assert!(status.error.unwrap().contains("Reconnect"));
}

#[tokio::test]
async fn a_keychain_error_is_shown_without_asking_to_reconnect() {
    let (database, service, credential, fake) = imap_service("locked@example.com");
    fake.fail_reads_with(Some("keychain is locked"));
    assert!(!credential.available());
    service.report_unavailable_password(&credential).await;
    // Repeating it with the same error changes nothing.
    service.report_unavailable_password(&credential).await;

    assert_eq!(account_status(&database, "locked@example.com"), "connected");
    let error = database
        .sync_status("locked@example.com")
        .unwrap()
        .error
        .unwrap();
    assert!(
        error.contains("Couldn't read the saved password from the keychain"),
        "{error}"
    );
    assert!(error.contains("keychain is locked"), "{error}");
}

#[tokio::test]
async fn a_password_saved_after_the_failed_read_is_not_flagged() {
    let (database, service, credential, _fake) = imap_service("saved@example.com");
    assert!(!credential.available());
    credential
        .save(&crate::credentials::ImapPassword {
            imap: "pw".into(),
            smtp: None,
        })
        .unwrap();
    service.report_unavailable_password(&credential).await;

    assert_eq!(account_status(&database, "saved@example.com"), "connected");
}

fn clear_mutation_backoff(database: &Database) {
    database
        .test_connection()
        .unwrap()
        .execute("UPDATE mutations SET next_attempt_at = NULL", [])
        .unwrap();
}

// A server that refuses a change without a reason (an uncoded IMAP `NO`)
// gets a bounded number of attempts, each after a backoff, and is then
// listed as failed with the server's text.
#[tokio::test]
async fn a_refused_mutation_is_retried_up_to_the_cap_then_fails() {
    let database = Arc::new(Database::open_memory());
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider {
        refused_mutation: true,
        ..ContractProvider::normal()
    };

    for attempt in 1..MAX_REFUSED_MUTATION_ATTEMPTS {
        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(provider.modifies.load(Ordering::SeqCst) as u32, attempt);
        let status = database.sync_status("default").unwrap();
        assert_eq!(status.pending_mutations, 1, "attempt {attempt} is retried");
        assert!(status.failed_mutations.is_empty(), "attempt {attempt}");
        // Not yet due: another delivery leaves it alone.
        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(provider.modifies.load(Ordering::SeqCst) as u32, attempt);
        clear_mutation_backoff(&database);
    }

    // The attempt at the cap is the last.
    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();
    assert_eq!(
        provider.modifies.load(Ordering::SeqCst) as u32,
        MAX_REFUSED_MUTATION_ATTEMPTS
    );
    let status = database.sync_status("default").unwrap();
    assert_eq!(status.pending_mutations, 0);
    assert_eq!(status.failed_mutations.len(), 1);
    assert!(status.failed_mutations[0]
        .error
        .contains("System Error (Failure)"));

    // Above the cap: a failed mutation is never claimed again.
    clear_mutation_backoff(&database);
    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();
    assert_eq!(
        provider.modifies.load(Ordering::SeqCst) as u32,
        MAX_REFUSED_MUTATION_ATTEMPTS
    );
}

#[tokio::test]
async fn transient_mutation_retries_up_to_cap_without_tainting_tail() {
    let database = Arc::new(Database::open_memory());
    let mut second = ContractProvider::message();
    second.id = "message-2".into();
    second.thread_id = "second-thread".into();
    database
        .upsert_thread("default", &[crate::mime::normalize(&second).unwrap()])
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "welcome".into(),
            value: false,
        })
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "default:second-thread".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider {
        transient_mutation_thread: Some("demo-welcome".into()),
        ..ContractProvider::normal()
    };

    let mut expected_modifies = 0;
    for attempt in 1..MAX_TRANSIENT_MUTATION_ATTEMPTS {
        expected_modifies += 1;
        assert!(matches!(
            deliver_mutations(&database, "default", &provider).await,
            Err(ProviderError::TransientTransport(_))
        ));
        assert_eq!(provider.modifies.load(Ordering::SeqCst), expected_modifies);

        // The unattempted tail row must not inherit the failing mutation's
        // attempt count, error, or backoff.
        let (state, attempts, last_error, next_attempt_at): (
            String,
            i64,
            Option<String>,
            Option<String>,
        ) = database
            .with_connection(|conn| {
                Ok(conn.query_row(
                    "SELECT state, attempts, last_error, next_attempt_at
                     FROM mutations WHERE thread_id = 'default:second-thread'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?)
            })
            .unwrap();
        assert_eq!(state, "pending");
        assert_eq!(attempts, 0);
        assert_eq!(last_error, None);
        assert_eq!(next_attempt_at, None);

        // On the next delivery pass while the failing row is backed off, the
        // tail row is delivered immediately if still pending.
        if attempt == 1 {
            expected_modifies += 1;
            deliver_mutations(&database, "default", &provider)
                .await
                .unwrap();
            assert_eq!(provider.modifies.load(Ordering::SeqCst), expected_modifies);
            let done_state: String = database
                .with_connection(|conn| {
                    Ok(conn.query_row(
                        "SELECT state FROM mutations WHERE thread_id = 'default:second-thread'",
                        [],
                        |row| row.get(0),
                    )?)
                })
                .unwrap();
            assert_eq!(done_state, "done");
            // Re-seed the tail row back to pending so every subsequent loop
            // iteration also asserts tail release.
            database
                .with_connection(|conn| {
                    conn.execute(
                        "UPDATE mutations SET state = 'pending', attempts = 0, last_error = NULL, next_attempt_at = NULL
                         WHERE thread_id = 'default:second-thread'",
                        [],
                    )?;
                    Ok(())
                })
                .unwrap();
        } else {
            // Drain the unattempted tail once we know it stayed untainted.
            let status = database.sync_status("default").unwrap();
            assert_eq!(status.pending_mutations, 2);
        }
        clear_mutation_backoff(&database);
    }

    // Attempt at the cap transitions the failing mutation to permanent failure
    // and leaves the tail mutation untainted so it finishes next.
    assert!(matches!(
        deliver_mutations(&database, "default", &provider).await,
        Err(ProviderError::TransientTransport(_))
    ));
    let status = database.sync_status("default").unwrap();
    assert_eq!(status.failed_mutations.len(), 1);
    assert_eq!(status.pending_mutations, 1);

    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();
    assert_eq!(
        database.sync_status("default").unwrap().pending_mutations,
        0
    );
}

// Regression pin for SLICE5A_BRIEF work item 5: a provider whose
// `MailMutate` returns `InvalidOperation` — exactly what the IMAP stubs do
// this phase — must make the queued local mutation roll back to a PERMANENT
// `failed` state, NOT retry forever and NOT wedge the queue. `InvalidOperation`
// is neither `retry_mutation()` nor `requires_reauthentication()`, so
// `deliver_mutations` rejects it with `next_attempt_at = None`, which
// `reject_mutation` records as `failed` (never re-claimed by
// `claim_mutations`, which only selects `pending`). This test fails loudly
// if that engine behaviour ever regresses into a retry loop.
#[tokio::test]
async fn an_invalid_operation_mutation_rolls_back_permanently_and_does_not_wedge() {
    let database = Arc::new(Database::open_memory());
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider {
        invalid_operation_mutation: true,
        ..ContractProvider::normal()
    };

    // One delivery attempt: the mutation is tried once and rejected.
    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();
    assert_eq!(
        provider.modifies.load(Ordering::SeqCst),
        1,
        "the mutation was attempted exactly once"
    );

    let status = database.sync_status("default").unwrap();
    assert_eq!(
        status.pending_mutations, 0,
        "nothing is left pending/running"
    );
    assert_eq!(status.failed_mutations.len(), 1, "it failed permanently");
    assert_eq!(status.failed_mutations[0].kind, "archive");

    // A second delivery pass must NOT re-attempt it — a `failed` row is
    // never re-claimed, so the queue is not wedged and does not retry.
    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();
    assert_eq!(
        provider.modifies.load(Ordering::SeqCst),
        1,
        "a failed InvalidOperation mutation is never retried"
    );
    assert_eq!(
        database
            .sync_status("default")
            .unwrap()
            .failed_mutations
            .len(),
        1
    );
}

#[test]
fn reports_a_failed_check_for_new_mail_per_account_until_the_next_success() {
    let database = Arc::new(Database::open_memory());
    database
        .fail_sync("default", "connection timed out")
        .unwrap();
    let status = database.sync_status("default").unwrap();
    assert_eq!(status.fetch_errors.len(), 1);
    assert_eq!(status.fetch_errors[0].account_id, "default");
    assert_eq!(status.fetch_errors[0].error, "connection timed out");

    database.finish_sync("default", "1").unwrap();
    assert!(database
        .sync_status("default")
        .unwrap()
        .fetch_errors
        .is_empty());
}

#[tokio::test]
async fn failed_mutations_can_be_retried_or_dismissed() {
    let database = Arc::new(Database::open_memory());
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let failing = ContractProvider {
        permanently_fail_mutation: true,
        ..ContractProvider::normal()
    };
    sync_with(&database, "default", &failing).await.unwrap();
    assert_eq!(
        database
            .sync_status("default")
            .unwrap()
            .failed_mutations
            .len(),
        1
    );

    assert_eq!(database.retry_failed_mutations().unwrap(), 1);
    let status = database.sync_status("default").unwrap();
    assert!(status.failed_mutations.is_empty());
    assert_eq!(status.pending_mutations, 1);
    assert_eq!(status.error, None);

    sync_with(&database, "default", &failing).await.unwrap();
    let status = database.sync_status("default").unwrap();
    assert_eq!(status.failed_mutations.len(), 1);
    assert_eq!(status.failed_mutations[0].attempts, 1);
    assert_eq!(status.state, "error");
    assert!(
        status.fetch_errors.is_empty(),
        "a failed action is not a failed check for new mail"
    );

    database.dismiss_sync_problems().unwrap();
    let status = database.sync_status("default").unwrap();
    assert!(status.failed_mutations.is_empty());
    assert_eq!(status.pending_mutations, 0);
    assert_eq!(status.error, None);
    assert_eq!(status.state, "idle");
}

#[tokio::test]
async fn rate_limit_resets_the_entire_remaining_claimed_batch_to_pending() {
    let database = Arc::new(Database::open_memory());
    let mut second = ContractProvider::message();
    second.id = "message-2".into();
    second.thread_id = "second-thread".into();
    database
        .upsert_thread("default", &[crate::mime::normalize(&second).unwrap()])
        .unwrap();
    // Two separately-delivered mutations (different threads, so each is
    // its own batch group). The provider fails every delivery attempt,
    // so only the first group is ever attempted — the regression this
    // guards against is the second, never-attempted group being left
    // `running` forever instead of also reset to `pending`.
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "default:second-thread".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider {
        fail_mutation: true,
        ..ContractProvider::normal()
    };
    assert!(matches!(
        sync_with(&database, "default", &provider).await,
        Err(ProviderError::RetryableServer(_))
    ));
    assert_eq!(
        database.sync_status("default").unwrap().pending_mutations,
        2,
        "both mutations must be retryable, not just the one actually attempted"
    );
}

#[test]
fn trashing_adds_trash_and_removes_inbox() {
    let mutation = PendingMutation {
        id: "m1".into(),
        provider_thread_id: "gmail-thread".into(),
        target_message_id: None,
        attempts: 1,
        mutation: ThreadMutation::Trash {
            thread_id: "welcome".into(),
            value: true,
        },
    };
    assert_eq!(
        mutation_labels(&mutation),
        (vec!["TRASH".to_string()], vec!["INBOX".to_string()]),
    );
}

#[test]
fn untrashing_restores_inbox_and_removes_trash() {
    let mutation = PendingMutation {
        id: "m1".into(),
        provider_thread_id: "gmail-thread".into(),
        target_message_id: None,
        attempts: 1,
        mutation: ThreadMutation::Trash {
            thread_id: "welcome".into(),
            value: false,
        },
    };
    assert_eq!(
        mutation_labels(&mutation),
        (vec!["INBOX".to_string()], vec!["TRASH".to_string()]),
    );
}

#[test]
fn marking_spam_adds_spam_and_removes_inbox() {
    let mutation = PendingMutation {
        id: "m1".into(),
        provider_thread_id: "gmail-thread".into(),
        target_message_id: None,
        attempts: 1,
        mutation: ThreadMutation::Spam {
            thread_id: "welcome".into(),
            value: true,
        },
    };
    assert_eq!(
        mutation_labels(&mutation),
        (vec!["SPAM".to_string()], vec!["INBOX".to_string()]),
    );
}

#[test]
fn undoing_spam_restores_inbox_and_removes_spam() {
    let mutation = PendingMutation {
        id: "m1".into(),
        provider_thread_id: "gmail-thread".into(),
        target_message_id: None,
        attempts: 1,
        mutation: ThreadMutation::Spam {
            thread_id: "welcome".into(),
            value: false,
        },
    };
    assert_eq!(
        mutation_labels(&mutation),
        (vec!["INBOX".to_string()], vec!["SPAM".to_string()]),
    );
}

#[test]
fn mutation_labels_covers_all_variants_both_values() {
    for (kind, expected) in [
        (
            ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            },
            (vec![], vec!["INBOX".to_string()]),
        ),
        (
            ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: false,
            },
            (vec!["INBOX".to_string()], vec![]),
        ),
        (
            ThreadMutation::Trash {
                thread_id: "welcome".into(),
                value: true,
            },
            (vec!["TRASH".to_string()], vec!["INBOX".to_string()]),
        ),
        (
            ThreadMutation::Trash {
                thread_id: "welcome".into(),
                value: false,
            },
            (vec!["INBOX".to_string()], vec!["TRASH".to_string()]),
        ),
        (
            ThreadMutation::Spam {
                thread_id: "welcome".into(),
                value: true,
            },
            (vec!["SPAM".to_string()], vec!["INBOX".to_string()]),
        ),
        (
            ThreadMutation::Spam {
                thread_id: "welcome".into(),
                value: false,
            },
            (vec!["INBOX".to_string()], vec!["SPAM".to_string()]),
        ),
        (
            ThreadMutation::Read {
                thread_id: "welcome".into(),
                value: true,
            },
            (vec![], vec!["UNREAD".to_string()]),
        ),
        (
            ThreadMutation::Read {
                thread_id: "welcome".into(),
                value: false,
            },
            (vec!["UNREAD".to_string()], vec![]),
        ),
        (
            ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: true,
            },
            (vec!["STARRED".to_string()], vec![]),
        ),
        (
            ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: false,
            },
            (vec![], vec!["STARRED".to_string()]),
        ),
        (
            ThreadMutation::Label {
                thread_id: "welcome".into(),
                label_id: "work".into(),
                value: true,
            },
            (vec!["work".to_string()], vec![]),
        ),
        (
            ThreadMutation::Label {
                thread_id: "welcome".into(),
                label_id: "work".into(),
                value: false,
            },
            (vec![], vec!["work".to_string()]),
        ),
    ] {
        let description = format!("{kind:?}");
        let mutation = PendingMutation {
            id: "m1".into(),
            provider_thread_id: "gmail-thread".into(),
            target_message_id: None,
            attempts: 1,
            mutation: kind,
        };
        assert_eq!(mutation_labels(&mutation), expected, "{description}");
    }
}

#[tokio::test]
async fn spam_delivery_batches_every_message_with_the_gmail_payload() {
    let database = Arc::new(Database::open_memory());
    let mut first = ContractProvider::message();
    first.id = "message-1".into();
    let mut second = ContractProvider::message();
    second.id = "message-2".into();
    database
        .upsert_thread(
            "default",
            &[
                crate::mime::normalize(&first).unwrap(),
                crate::mime::normalize(&second).unwrap(),
            ],
        )
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Spam {
            thread_id: "default:gmail-thread".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider::normal();

    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();

    assert_eq!(
        *provider.message_modifies.lock().unwrap(),
        vec![(
            vec!["message-1".to_string(), "message-2".to_string()],
            vec!["SPAM".to_string()],
            vec!["INBOX".to_string()],
        )],
    );
}

#[tokio::test]
async fn metadata_targets_root_and_mark_unread_targets_captured_latest_message() {
    let database = Arc::new(Database::open_memory());
    let mut root = ContractProvider::message();
    root.id = "root-message".into();
    root.internal_date = "1700000000000".into();
    let mut latest = ContractProvider::message();
    latest.id = "latest-message".into();
    latest.internal_date = "1700000001000".into();
    database
        .upsert_thread(
            "default",
            &[
                crate::mime::normalize(&latest).unwrap(),
                crate::mime::normalize(&root).unwrap(),
            ],
        )
        .unwrap();
    database
        .mutate_threads(&[
            ThreadMutation::Star {
                thread_id: "default:gmail-thread".into(),
                value: true,
            },
            ThreadMutation::Label {
                thread_id: "default:gmail-thread".into(),
                label_id: "Label_project".into(),
                value: true,
            },
            ThreadMutation::Read {
                thread_id: "default:gmail-thread".into(),
                value: false,
            },
        ])
        .unwrap();

    // Delivery is deliberately delayed until a newer message exists. The
    // unread action must still target the message that was latest when the
    // user performed it.
    let mut newer = ContractProvider::message();
    newer.id = "newer-message".into();
    newer.internal_date = "1700000002000".into();
    database
        .upsert_thread(
            "default",
            &[
                crate::mime::normalize(&root).unwrap(),
                crate::mime::normalize(&latest).unwrap(),
                crate::mime::normalize(&newer).unwrap(),
            ],
        )
        .unwrap();
    let provider = ContractProvider::normal();

    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();

    assert_eq!(
        *provider.message_modifies.lock().unwrap(),
        vec![
            (
                vec!["root-message".to_string()],
                vec!["STARRED".to_string()],
                vec![],
            ),
            (
                vec!["root-message".to_string()],
                vec!["Label_project".to_string()],
                vec![],
            ),
            (
                vec!["latest-message".to_string()],
                vec!["UNREAD".to_string()],
                vec![],
            ),
        ],
    );
}

#[tokio::test]
async fn mark_read_and_archive_remain_thread_wide() {
    let database = Arc::new(Database::open_memory());
    let message = ContractProvider::message();
    database
        .upsert_thread("default", &[crate::mime::normalize(&message).unwrap()])
        .unwrap();
    database
        .mutate_threads(&[
            ThreadMutation::Read {
                thread_id: "default:gmail-thread".into(),
                value: true,
            },
            ThreadMutation::Archive {
                thread_id: "default:gmail-thread".into(),
                value: true,
            },
        ])
        .unwrap();
    let provider = ContractProvider::normal();

    deliver_mutations(&database, "default", &provider)
        .await
        .unwrap();

    assert_eq!(provider.modifies.load(Ordering::SeqCst), 2);
    assert!(provider.message_modifies.lock().unwrap().is_empty());
}

#[test]
fn resume_catch_up_skips_inside_the_poll_interval() {
    let start = Instant::now();
    assert!(should_skip_stale_sync(
        Some(start),
        start + Duration::from_secs(1),
        MIN_POLL_INTERVAL,
    ));
    assert!(!should_skip_stale_sync(
        Some(start),
        start + MIN_POLL_INTERVAL,
        MIN_POLL_INTERVAL,
    ));
    assert!(!should_skip_stale_sync(None, start, MIN_POLL_INTERVAL));
}

#[tokio::test]
async fn inactivity_flush_skips_provider_when_nothing_is_pending() {
    let database = Arc::new(Database::open_memory());
    let provider = ContractProvider::normal();
    flush_pending_with(&database, "default", &provider)
        .await
        .unwrap();
    assert_eq!(provider.modifies.load(Ordering::SeqCst), 0);
    assert_eq!(provider.full_lists.load(Ordering::SeqCst), 0);
}

struct ReconcileProvider {
    inbox_ids: Vec<String>,
    threads: std::collections::HashMap<String, RawMessage>,
    list_calls: AtomicUsize,
    fail_thread_once: StdMutex<Option<String>>,
    /// Thread ids this provider rejects the way Gmail answers a locally
    /// minted id: a permanent 400 "Invalid id value".
    invalid_thread_ids: Vec<String>,
    /// Thread ids Gmail rejects with a 400 that doesn't say the id is
    /// invalid, such as `failedPrecondition`.
    rejected_thread_ids: Vec<String>,
}

#[async_trait]
impl MailSync for ReconcileProvider {
    async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
        Ok(SyncCursor::new("resynced"))
    }

    async fn list_inbox(&self, page: Option<&str>) -> ProviderResult<ThreadPage> {
        assert!(page.is_none());
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        Ok(ThreadPage {
            thread_ids: self.inbox_ids.clone(),
            next: None,
        })
    }

    async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
        if self.invalid_thread_ids.iter().any(|invalid| invalid == id) {
            // Gmail's structured invalid-id answer is reported as NotFound
            // by the provider (`is_invalid_identifier`).
            return Err(ProviderError::NotFound);
        }
        if self.rejected_thread_ids.iter().any(|thread| thread == id) {
            return Err(ProviderError::InvalidOperation(
                "400 Bad Request: Precondition check failed (failedPrecondition)".into(),
            ));
        }
        let mut fail_thread = self.fail_thread_once.lock().unwrap();
        if fail_thread.as_deref() == Some(id) {
            fail_thread.take();
            return Err(ProviderError::RetryableServer("rate limited".into()));
        }
        drop(fail_thread);
        Ok(vec![self
            .threads
            .get(id)
            .unwrap_or_else(|| panic!("unexpected thread id: {id}"))
            .clone()])
    }

    async fn poll(&self, _cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        Ok(SyncBatch {
            changed_threads: vec![],
            cursor: SyncCursor::new("resynced"),
            more: false,
        })
    }
}

#[async_trait]
impl MailMutate for ReconcileProvider {
    async fn modify_thread(
        &self,
        _id: &str,
        _add: &[String],
        _remove: &[String],
    ) -> ProviderResult<()> {
        // Delivering the setup mutation that produced this provider's
        // "already archived locally" fixture state (see
        // `full_sync_preserves_already_archived_threads`) — treat it as
        // a successful, already-applied Gmail-side change.
        Ok(())
    }

    async fn modify_messages(
        &self,
        _ids: &[String],
        _add: &[String],
        _remove: &[String],
    ) -> ProviderResult<()> {
        unreachable!()
    }

    async fn list_labels(&self) -> ProviderResult<Vec<Label>> {
        unreachable!()
    }

    async fn create_label(&self, _name: &str) -> ProviderResult<Label> {
        unreachable!()
    }

    async fn update_label(&self, _id: &str, _name: &str) -> ProviderResult<Label> {
        unreachable!()
    }

    async fn delete_label(&self, _id: &str) -> ProviderResult<()> {
        unreachable!()
    }
}

#[tokio::test]
async fn reconcile_inbox_corrects_drift_without_touching_undrifted_threads() {
    // A distinct account id so the demo threads `Database::open_memory`
    // seeds under "default" don't factor into the inbox diff.
    let account = "acct";
    let database = Arc::new(Database::open_memory());

    // Locally archived, but Gmail's live INBOX listing says it's back —
    // the exact scenario a missed/delayed label change produces.
    let mut restored = ContractProvider::message();
    restored.id = "restored-message".into();
    restored.thread_id = "restored-thread".into();
    database
        .upsert_thread(account, &[crate::mime::normalize(&restored).unwrap()])
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: format!("{account}:restored-thread"),
            value: true,
        })
        .unwrap();

    // Locally still shown as inbox, but Gmail no longer lists it there.
    let mut orphaned = ContractProvider::message();
    orphaned.id = "orphaned-message".into();
    orphaned.thread_id = "orphaned-thread".into();
    database
        .upsert_thread(account, &[crate::mime::normalize(&orphaned).unwrap()])
        .unwrap();

    // Untouched by drift: stays archived, and reconcile must never fetch it.
    let mut settled = ContractProvider::message();
    settled.id = "settled-message".into();
    settled.thread_id = "settled-thread".into();
    settled.label_ids = vec![];
    database
        .upsert_thread(account, &[crate::mime::normalize(&settled).unwrap()])
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: format!("{account}:settled-thread"),
            value: true,
        })
        .unwrap();
    // Drift means the archives already reached Gmail (or were lost);
    // an undelivered archive is the user's pending intent, which
    // reconcile keeps instead (see
    // `reconcile_keeps_an_archive_that_has_not_been_delivered_yet`).
    database
        .test_connection()
        .unwrap()
        .execute("UPDATE mutations SET state = 'done'", [])
        .unwrap();

    assert!(
        database
            .list_all_mail(Some(account))
            .unwrap()
            .iter()
            .find(|thread| thread.id == format!("{account}:restored-thread"))
            .unwrap()
            .archived
    );

    let mut server_orphaned = ContractProvider::message();
    server_orphaned.id = "orphaned-message".into();
    server_orphaned.thread_id = "orphaned-thread".into();
    server_orphaned.label_ids = vec![];

    let provider = ReconcileProvider {
        inbox_ids: vec!["restored-thread".into()],
        threads: [
            ("restored-thread".to_string(), restored),
            ("orphaned-thread".to_string(), server_orphaned),
        ]
        .into_iter()
        .collect(),
        list_calls: AtomicUsize::new(0),
        fail_thread_once: StdMutex::new(None),
        invalid_thread_ids: vec![],
        rejected_thread_ids: vec![],
    };

    reconcile_inbox(&database, account, &provider)
        .await
        .unwrap();

    let threads = database.list_all_mail(Some(account)).unwrap();
    let restored = threads
        .iter()
        .find(|thread| thread.id == format!("{account}:restored-thread"))
        .unwrap();
    assert!(
        !restored.archived,
        "drifted-back thread must be un-archived"
    );

    let orphaned = threads
        .iter()
        .find(|thread| thread.id == format!("{account}:orphaned-thread"))
        .unwrap();
    assert!(orphaned.archived, "drifted-away thread must be archived");
}

#[tokio::test]
async fn reconcile_keeps_an_archive_that_has_not_been_delivered_yet() {
    let account = "acct";
    let database = Arc::new(Database::open_memory());
    let mut pending = ContractProvider::message();
    pending.id = "pending-message".into();
    pending.thread_id = "pending-thread".into();
    database
        .upsert_thread(account, &[crate::mime::normalize(&pending).unwrap()])
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: format!("{account}:pending-thread"),
            value: true,
        })
        .unwrap();

    // Gmail still lists it in INBOX because the archive hasn't reached it.
    let provider = ReconcileProvider {
        inbox_ids: vec!["pending-thread".into()],
        threads: [("pending-thread".to_string(), pending)]
            .into_iter()
            .collect(),
        list_calls: AtomicUsize::new(0),
        fail_thread_once: StdMutex::new(None),
        invalid_thread_ids: vec![],
        rejected_thread_ids: vec![],
    };
    reconcile_inbox(&database, account, &provider)
        .await
        .unwrap();

    let thread = database
        .list_all_mail(Some(account))
        .unwrap()
        .into_iter()
        .find(|thread| thread.id == format!("{account}:pending-thread"))
        .unwrap();
    assert!(
        thread.archived,
        "the user's pending archive must survive reconciliation"
    );
    let pending: i64 = database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM mutations WHERE state = 'pending'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pending, 1);
}

#[tokio::test]
async fn failed_reconciliation_remains_due_until_a_successful_retry() {
    let account = "acct-reconcile-retry";
    let database = Arc::new(Database::open_memory());
    database
        .test_connection()
        .unwrap()
        .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
        .unwrap();

    let mut message = ContractProvider::message();
    message.id = "retry-message".into();
    message.thread_id = "retry-thread".into();
    let provider = ReconcileProvider {
        inbox_ids: vec!["retry-thread".into()],
        threads: [("retry-thread".to_string(), message)]
            .into_iter()
            .collect(),
        list_calls: AtomicUsize::new(0),
        fail_thread_once: StdMutex::new(Some("retry-thread".into())),
        invalid_thread_ids: vec![],
        rejected_thread_ids: vec![],
    };

    assert!(reconcile_and_mark(&database, account, &provider)
        .await
        .is_err());
    assert!(database.reconciliation_due(account, 1).unwrap());

    reconcile_and_mark(&database, account, &provider)
        .await
        .unwrap();
    assert!(!database.reconciliation_due(account, 1).unwrap());
    assert_eq!(provider.list_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn reconciliation_with_revoked_credentials_pauses_the_account() {
    struct RevokedProvider;
    inert_mail_fetch!(RevokedProvider);
    #[async_trait]
    impl MailSync for RevokedProvider {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }
        async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
            Err(ProviderError::ReauthenticationRequired(
                "401 Unauthorized".into(),
            ))
        }
        async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
            unreachable!()
        }
        async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
            unreachable!()
        }
    }
    let account = "work@example.com";
    let database = Arc::new(Database::open_memory());
    database.adopt_account(account).unwrap();

    assert!(reconcile_and_mark(&database, account, &RevokedProvider)
        .await
        .is_err());

    assert!(database.account_needs_reauth(account).unwrap());
    assert!(database.reconciliation_due(account, 1).unwrap());
}

#[tokio::test]
async fn full_sync_preserves_already_archived_threads() {
    // A fresh account (no cursor yet), so `sync_with` routes through
    // `full_sync` — the regression this guards against previously wiped
    // every cached thread here before relisting only the server's
    // current INBOX, permanently losing anything the user had archived.
    let account = "acct-full-sync";
    let database = Arc::new(Database::open_memory());
    // A plain new-account sync_state row, deliberately not going through
    // `adopt_account` — that call migrates `Database::open_memory()`'s
    // local-only demo thread onto the first adopted account, which would
    // otherwise leak into this test's fixture.
    database
        .test_connection()
        .unwrap()
        .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
        .unwrap();

    let mut archived = ContractProvider::message();
    archived.id = "archived-message".into();
    archived.thread_id = "archived-thread".into();
    database
        .upsert_thread(account, &[crate::mime::normalize(&archived).unwrap()])
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: format!("{account}:archived-thread"),
            value: true,
        })
        .unwrap();

    // This thread exists in both inbox snapshots, but its cached contents
    // predate the expired cursor. Recovery must refresh it even though its
    // inbox membership did not drift.
    let mut stale_common = ContractProvider::message();
    stale_common.id = "common-message".into();
    stale_common.thread_id = "common-thread".into();
    // The inbox preview comes from the latest message's body, so the body
    // marks which copy of the thread is cached.
    stale_common.payload.body.data = Some(URL_SAFE_NO_PAD.encode("stale body"));
    database
        .upsert_thread(account, &[crate::mime::normalize(&stale_common).unwrap()])
        .unwrap();
    let mut fresh_common = stale_common;
    fresh_common.payload.body.data = Some(URL_SAFE_NO_PAD.encode("fresh body"));

    let mut inbox_message = ContractProvider::message();
    inbox_message.id = "inbox-message".into();
    inbox_message.thread_id = "inbox-thread".into();
    let provider = ReconcileProvider {
        inbox_ids: vec!["common-thread".into(), "inbox-thread".into()],
        threads: [
            ("common-thread".to_string(), fresh_common),
            ("inbox-thread".to_string(), inbox_message),
        ]
        .into_iter()
        .collect(),
        list_calls: AtomicUsize::new(0),
        fail_thread_once: StdMutex::new(None),
        invalid_thread_ids: vec![],
        rejected_thread_ids: vec![],
    };

    sync_with(&database, account, &provider).await.unwrap();

    let threads = database.list_all_mail(Some(account)).unwrap();
    let archived_thread = threads
        .iter()
        .find(|thread| thread.id == format!("{account}:archived-thread"))
        .expect("a full resync must never delete an already-archived thread");
    assert!(archived_thread.archived);
    assert!(
        threads
            .iter()
            .any(|thread| thread.id == format!("{account}:inbox-thread")),
        "the server's current inbox listing must still be ingested"
    );
    assert_eq!(
        threads
            .iter()
            .find(|thread| thread.id == format!("{account}:common-thread"))
            .unwrap()
            .snippet,
        "fresh body",
        "cursor recovery must refresh threads common to both inbox snapshots"
    );
}

#[tokio::test]
async fn interrupted_full_sync_resumes_its_durable_recovery_generation() {
    let account = "acct-resume";
    let database = Arc::new(Database::open_memory());
    database
        .test_connection()
        .unwrap()
        .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
        .unwrap();

    let mut message = ContractProvider::message();
    message.id = "resume-message".into();
    message.thread_id = "resume-thread".into();
    let provider = ReconcileProvider {
        inbox_ids: vec!["resume-thread".into()],
        threads: [("resume-thread".to_string(), message)]
            .into_iter()
            .collect(),
        list_calls: AtomicUsize::new(0),
        fail_thread_once: StdMutex::new(Some("resume-thread".into())),
        invalid_thread_ids: vec![],
        rejected_thread_ids: vec![],
    };

    assert!(matches!(
        sync_with(&database, account, &provider).await,
        Err(ProviderError::RetryableServer(_))
    ));
    assert_eq!(provider.list_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        database.recovery_cursor(account).unwrap().as_deref(),
        Some("resynced")
    );

    sync_with(&database, account, &provider).await.unwrap();
    assert_eq!(
        provider.list_calls.load(Ordering::SeqCst),
        1,
        "recovery should resume its saved generation rather than relisting"
    );
    assert!(database.recovery_cursor(account).unwrap().is_none());
    assert_eq!(
        database.cursor(account).unwrap().as_deref(),
        Some("resynced")
    );
}

#[tokio::test]
async fn a_thread_the_provider_permanently_rejects_is_dropped_not_wedged() {
    // Regression: a locally seeded fixture thread (provider id
    // "demo-welcome") adopted onto a real account joined every full
    // sync's recovery set. Gmail answers such an id with 400 "Invalid
    // id value" — `InvalidOperation`, not `NotFound` — which aborted
    // each round before `finish_sync` could run, so the account
    // re-fetched the same threads forever and never recorded a
    // successful sync.
    let account = "acct-invalid-thread-id";
    let database = Arc::new(Database::open_memory());
    database
        .test_connection()
        .unwrap()
        .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
        .unwrap();

    // The fixture thread: cached locally, in the inbox, and never
    // fetchable from the provider.
    let mut fixture = ContractProvider::message();
    fixture.id = "fixture-message".into();
    fixture.thread_id = "demo-welcome".into();
    database
        .upsert_thread(account, &[crate::mime::normalize(&fixture).unwrap()])
        .unwrap();

    let mut real = ContractProvider::message();
    real.id = "real-message".into();
    real.thread_id = "real-thread".into();
    let provider = ReconcileProvider {
        inbox_ids: vec!["real-thread".into()],
        threads: [("real-thread".to_string(), real)].into_iter().collect(),
        list_calls: AtomicUsize::new(0),
        fail_thread_once: StdMutex::new(None),
        invalid_thread_ids: vec!["demo-welcome".into()],
        rejected_thread_ids: vec![],
    };

    sync_with(&database, account, &provider).await.unwrap();

    let threads = database.list_all_mail(Some(account)).unwrap();
    assert!(
        threads
            .iter()
            .any(|thread| thread.id == format!("{account}:real-thread")),
        "the server's current inbox listing must still be ingested"
    );
    assert!(
        threads
            .iter()
            .all(|thread| thread.id != format!("{account}:demo-welcome")),
        "a thread the provider permanently rejects must be dropped locally"
    );
    // The round completed instead of wedging, so success was recorded.
    assert_eq!(
        database.cursor(account).unwrap().as_deref(),
        Some("resynced")
    );
    assert!(database
        .sync_status(account)
        .unwrap()
        .last_successful_sync
        .is_some());
}

#[tokio::test]
async fn a_thread_the_provider_rejects_without_calling_it_gone_is_kept_and_does_not_wedge() {
    // A 400 that isn't Gmail's invalid-id answer says nothing about
    // whether the thread exists. The local copy stays, the rest of the
    // round is ingested, and the round still records success.
    let account = "acct-rejected-thread";
    let database = Arc::new(Database::open_memory());
    database
        .test_connection()
        .unwrap()
        .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
        .unwrap();
    let mut existing = ContractProvider::message();
    existing.id = "kept-message".into();
    existing.thread_id = "kept-thread".into();
    database
        .upsert_thread(account, &[crate::mime::normalize(&existing).unwrap()])
        .unwrap();
    let mut real = ContractProvider::message();
    real.id = "real-message".into();
    real.thread_id = "real-thread".into();
    let provider = ReconcileProvider {
        inbox_ids: vec!["real-thread".into()],
        threads: [("real-thread".to_string(), real)].into_iter().collect(),
        list_calls: AtomicUsize::new(0),
        fail_thread_once: StdMutex::new(None),
        invalid_thread_ids: vec![],
        rejected_thread_ids: vec!["kept-thread".into()],
    };

    sync_with(&database, account, &provider).await.unwrap();

    let threads = database.list_all_mail(Some(account)).unwrap();
    for id in ["kept-thread", "real-thread"] {
        assert!(
            threads
                .iter()
                .any(|thread| thread.id == format!("{account}:{id}")),
            "{id} must be present"
        );
    }
    assert!(database
        .sync_status(account)
        .unwrap()
        .last_successful_sync
        .is_some());
}

#[tokio::test]
async fn inactivity_flush_delivers_pending_mutations_without_listing() {
    let database = Arc::new(Database::open_memory());
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let provider = ContractProvider::normal();
    flush_pending_with(&database, "default", &provider)
        .await
        .unwrap();
    assert_eq!(provider.modifies.load(Ordering::SeqCst), 1);
    assert_eq!(provider.full_lists.load(Ordering::SeqCst), 0);
    assert_eq!(
        database.sync_status("default").unwrap().pending_mutations,
        0
    );
}

const BACKFILL_ACCOUNT: &str = "me@example.com";

/// Fake Gmail whose `in:sent` search answers from fixed pages, keyed by
/// page token (`""` for the first page).
struct SentBackfillProvider {
    pages: std::collections::HashMap<String, (Vec<String>, Option<String>)>,
    missing_threads: Vec<String>,
    expired_tokens: Vec<String>,
    searches: AtomicUsize,
    fetched: StdMutex<Vec<String>>,
}

impl SentBackfillProvider {
    fn new(pages: &[(&str, &[&str], Option<&str>)]) -> Self {
        Self {
            pages: pages
                .iter()
                .map(|(token, ids, next)| {
                    (
                        token.to_string(),
                        (
                            ids.iter().map(|id| id.to_string()).collect(),
                            next.map(str::to_string),
                        ),
                    )
                })
                .collect(),
            missing_threads: vec![],
            expired_tokens: vec![],
            searches: AtomicUsize::new(0),
            fetched: StdMutex::new(vec![]),
        }
    }

    fn fetched(&self) -> Vec<String> {
        self.fetched.lock().unwrap().clone()
    }
}

fn sent_message(thread_id: &str) -> RawMessage {
    let mut message = ContractProvider::message();
    message.id = format!("{thread_id}-message");
    message.thread_id = thread_id.into();
    message.label_ids = vec!["SENT".into()];
    message.payload.headers = vec![
        MimeHeader {
            name: "Subject".into(),
            value: format!("About {thread_id}"),
        },
        MimeHeader {
            name: "From".into(),
            value: format!("Me <{BACKFILL_ACCOUNT}>"),
        },
        MimeHeader {
            name: "To".into(),
            value: format!("Person <{thread_id}@example.org>"),
        },
    ];
    message
}

#[async_trait]
impl MailSync for SentBackfillProvider {
    async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
        unreachable!()
    }
    async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
        unreachable!()
    }
    async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
        unreachable!()
    }
    async fn search(&self, query: &str, page: Option<&str>) -> ProviderResult<ThreadPage> {
        assert_eq!(query, SENT_BACKFILL_QUERY);
        self.searches.fetch_add(1, Ordering::SeqCst);
        let token = page.unwrap_or_default();
        if self.expired_tokens.iter().any(|expired| expired == token) {
            return Err(ProviderError::InvalidOperation(
                "400 Invalid pageToken".into(),
            ));
        }
        let (thread_ids, next) = self.pages.get(token).cloned().expect("known page token");
        Ok(ThreadPage { thread_ids, next })
    }
    async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
        self.fetched.lock().unwrap().push(id.to_string());
        if self.missing_threads.iter().any(|missing| missing == id) {
            return Err(ProviderError::NotFound);
        }
        Ok(vec![sent_message(id)])
    }
}

fn backfill_database() -> Arc<Database> {
    let database = Arc::new(Database::open_memory());
    database
        .test_connection()
        .unwrap()
        .execute(
            "INSERT INTO sync_state(account_id, cursor) VALUES (?1, 'synced')",
            [BACKFILL_ACCOUNT],
        )
        .unwrap();
    database
}

async fn run_sent_backfill(database: &Arc<Database>, provider: &SentBackfillProvider) -> usize {
    let mut steps = 0;
    while backfill_sent_step(database, BACKFILL_ACCOUNT, provider)
        .await
        .unwrap()
    {
        steps += 1;
        assert!(steps < 100, "backfill never finished");
    }
    steps + 1
}

#[tokio::test]
async fn sent_backfill_imports_uncached_sent_threads_as_contacts() {
    let database = backfill_database();
    let provider = SentBackfillProvider::new(&[
        ("", &["cached", "older"], Some("p2")),
        ("p2", &["oldest"], None),
    ]);
    ingest_threads(
        &database,
        BACKFILL_ACCOUNT,
        &provider,
        vec!["cached".into()],
    )
    .await
    .unwrap();
    provider.fetched.lock().unwrap().clear();

    run_sent_backfill(&database, &provider).await;

    assert_eq!(provider.fetched(), ["older", "oldest"]);
    assert_eq!(
        database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
        None
    );
    let contacts = database
        .list_contact_suggestions(BACKFILL_ACCOUNT, "", 50)
        .unwrap();
    for email in [
        "cached@example.org",
        "older@example.org",
        "oldest@example.org",
    ] {
        let contact = contacts
            .iter()
            .find(|contact| contact.email == email)
            .unwrap_or_else(|| panic!("{email} missing from {contacts:?}"));
        assert_eq!(contact.sent_count, 1);
    }

    // Finished for good: later polls don't search again.
    let searches = provider.searches.load(Ordering::SeqCst);
    assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
        .await
        .unwrap());
    assert_eq!(provider.searches.load(Ordering::SeqCst), searches);
}

#[tokio::test]
async fn sent_backfill_bounds_fetches_per_step_and_resumes_mid_page() {
    let database = backfill_database();
    let ids = (0..SENT_BACKFILL_FETCHES_PER_STEP + 5)
        .map(|index| format!("thread-{index}"))
        .collect::<Vec<_>>();
    let id_refs = ids.iter().map(String::as_str).collect::<Vec<_>>();
    let provider = SentBackfillProvider::new(&[("", &id_refs, None)]);

    assert!(backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
        .await
        .unwrap());
    assert_eq!(provider.fetched().len(), SENT_BACKFILL_FETCHES_PER_STEP);
    assert_eq!(
        database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
        Some(SentBackfillProgress {
            page: None,
            offset: SENT_BACKFILL_FETCHES_PER_STEP,
            scanned: 0
        })
    );

    assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
        .await
        .unwrap());
    assert_eq!(provider.fetched(), ids);
}

#[tokio::test]
async fn sent_backfill_moves_past_threads_that_never_import() {
    let database = backfill_database();
    let ids = (0..SENT_BACKFILL_FETCHES_PER_STEP + 1)
        .map(|index| format!("gone-{index}"))
        .chain(["kept".to_string()])
        .collect::<Vec<_>>();
    let id_refs = ids.iter().map(String::as_str).collect::<Vec<_>>();
    let mut provider = SentBackfillProvider::new(&[("", &id_refs, None)]);
    provider.missing_threads = ids[..ids.len() - 1].to_vec();

    assert_eq!(run_sent_backfill(&database, &provider).await, 2);
    assert_eq!(provider.fetched(), ids);
    assert!(database
        .list_contact_suggestions(BACKFILL_ACCOUNT, "kept", 5)
        .unwrap()
        .iter()
        .any(|contact| contact.email == "kept@example.org"));
}

#[tokio::test]
async fn sent_backfill_restarts_when_a_page_token_expires() {
    let database = backfill_database();
    let mut provider = SentBackfillProvider::new(&[("", &["fresh"], None)]);
    provider.expired_tokens = vec!["stale".into()];
    database
        .record_sent_backfill(
            BACKFILL_ACCOUNT,
            Some(&SentBackfillProgress {
                page: Some("stale".into()),
                offset: 3,
                scanned: 100,
            }),
        )
        .unwrap();

    assert!(backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
        .await
        .unwrap());
    assert_eq!(
        database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
        Some(SentBackfillProgress::default())
    );
    run_sent_backfill(&database, &provider).await;
    assert_eq!(provider.fetched(), ["fresh"]);
}

#[tokio::test]
async fn sent_backfill_stops_at_the_thread_limit() {
    let database = backfill_database();
    let provider = SentBackfillProvider::new(&[("p9", &["last", "beyond"], Some("p10"))]);
    database
        .record_sent_backfill(
            BACKFILL_ACCOUNT,
            Some(&SentBackfillProgress {
                page: Some("p9".into()),
                offset: 0,
                scanned: MAX_SENT_BACKFILL_THREADS - 1,
            }),
        )
        .unwrap();

    assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
        .await
        .unwrap());
    assert_eq!(provider.fetched(), ["last"]);
    assert_eq!(
        database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
        None
    );
}

#[tokio::test]
async fn sent_backfill_surfaces_transient_failures_without_losing_progress() {
    struct FlakySearch;
    inert_mail_fetch!(FlakySearch);
    #[async_trait]
    impl MailSync for FlakySearch {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }
        async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
            unreachable!()
        }
        async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
            unreachable!()
        }
        async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
            unreachable!()
        }
        async fn search(&self, _: &str, _: Option<&str>) -> ProviderResult<ThreadPage> {
            Err(ProviderError::RetryableServer("503".into()))
        }
    }
    let database = backfill_database();
    let saved = SentBackfillProgress {
        page: Some("p3".into()),
        offset: 7,
        scanned: 200,
    };
    database
        .record_sent_backfill(BACKFILL_ACCOUNT, Some(&saved))
        .unwrap();

    assert!(
        backfill_sent_step(&database, BACKFILL_ACCOUNT, &FlakySearch)
            .await
            .is_err()
    );
    assert_eq!(
        database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
        Some(saved)
    );
}

// Phase 5 run 4: flipping `server_search` on for IMAP makes
// `backfill_sent_if_pending` call `provider.search(SENT_BACKFILL_QUERY, ..)`
// for IMAP accounts too. SENT_BACKFILL_QUERY is `in:sent -in:trash -in:spam`;
// the negations (`-in:trash`, `-in:spam`) are `Raw` tokens the IMAP renderer
// SKIPS (proven in `provider::imap::search` renderer tests and in the
// provider's `search_exec::a_skipped_query_makes_no_network_call_and_returns
// _empty`), so an IMAP `search()` returns an EMPTY page. This must make the
// Sent backfill finish AT ONCE: no fetch, no error, progress cleared, and no
// repeated work on later polls. Proven here through `backfill_sent_step` with
// an IMAP-shaped provider that returns what the IMAP `search()` returns for
// that query (an empty page) — provider-neutrally, no branching on kind.
#[tokio::test]
async fn imap_sent_backfill_finishes_at_once_because_the_negated_query_is_skipped() {
    // An IMAP-SHAPED provider: server_search is on, but `search()` for the
    // negated query returns an empty page (what the real IMAP search does
    // for a Skipped render). Driven through `backfill_sent_step`.
    struct ImapShapedSearch {
        searches: AtomicUsize,
    }
    inert_mail_fetch!(ImapShapedSearch);
    #[async_trait]
    impl MailSync for ImapShapedSearch {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }
        async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
            unreachable!()
        }
        async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
            unreachable!()
        }
        async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
            // The backfill must never fetch: the page is empty.
            panic!("backfill must not fetch when the server search is skipped");
        }
        async fn search(&self, query: &str, _: Option<&str>) -> ProviderResult<ThreadPage> {
            assert_eq!(query, SENT_BACKFILL_QUERY);
            self.searches.fetch_add(1, Ordering::SeqCst);
            // A Skipped render => empty page, next: None (no error).
            Ok(ThreadPage::default())
        }
    }

    let database = backfill_database();
    let provider = ImapShapedSearch {
        searches: AtomicUsize::new(0),
    };
    // Finishes at once: no more work, no error.
    assert!(
        !backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
            .await
            .unwrap(),
        "an empty search finishes the Sent backfill in one step"
    );
    // Progress cleared (nothing left to resume), so later polls don't loop.
    assert_eq!(
        database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
        None
    );
    assert_eq!(
        provider.searches.load(Ordering::SeqCst),
        1,
        "exactly one search, then done — no repeated scanning every poll"
    );
    // A follow-up step does nothing (progress is cleared) and never searches
    // again.
    assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
        .await
        .unwrap());
    assert_eq!(
        provider.searches.load(Ordering::SeqCst),
        1,
        "no repeated work"
    );
}

fn imap_label_test_service() -> (Arc<Database>, SyncService) {
    let account = "me@proton.me";
    let database = Arc::new(Database::open_memory());
    database
        .adopt_mail_account(account, crate::models::MailProviderKind::Imap)
        .unwrap();
    let settings = crate::provider::imap::ImapAccountSettings {
        label_storage: crate::provider::imap::LabelStorage::Folders,
        label_container: Some("Labels".into()),
        ..crate::test_util::fixtures::imap_settings()
    };
    database
        .save_imap_account_settings(account, &settings)
        .unwrap();
    let store = crate::provider::imap::ImapStateStore::new(database.clone(), account);
    for (name, special) in [("INBOX", None), ("Labels/Clients", None)] {
        store
            .upsert_mailbox(&crate::provider::imap::ImapMailbox {
                name: name.into(),
                delimiter: Some("/".into()),
                special_use: special.map(str::to_string),
                uidvalidity: 1,
                uidnext: 1,
                highestmodseq: None,
                permanent_flags_json: None,
                permanent_keywords: None,
            })
            .unwrap();
    }
    let service = SyncService::new(
        database.clone(),
        AccountAuth::Imap(crate::auth::ImapCredential::for_account(account)),
    );
    (database, service)
}

#[tokio::test]
async fn imap_list_labels_does_not_block_on_sync_gate() {
    let (database, service) = imap_label_test_service();
    let _held_gate = service.gate.lock().await;

    let labels = tokio::time::timeout(Duration::from_secs(2), service.list_labels())
        .await
        .expect("IMAP list_labels must not wait on SyncService::gate")
        .expect("IMAP list_labels succeeds from local DB");
    let clients = labels
        .iter()
        .find(|label| label.name == "Clients")
        .expect("expected Labels/Clients in labels");
    assert_eq!(
        database.label_ids_named("me@proton.me", "Clients").unwrap(),
        vec![clients.id.clone()]
    );
}

#[tokio::test]
async fn imap_list_labels_rejects_retired_account() {
    let (_database, service) = imap_label_test_service();
    service.retire().await;
    let error = service.list_labels().await.unwrap_err();
    assert!(error.contains(ACCOUNT_REMOVED), "{error}");
}

#[tokio::test]
async fn due_snooze_pulls_peer_cancellation_before_waking() {
    use crate::replicated_sync::{
        pull_from_transports, push_local_state, LocalKeys, ReplicatedSync,
    };
    use std::collections::BTreeMap;
    use threestrands_sync_envelope::{DeviceId as EnvelopeDeviceId, HybridSigningKey};
    use threestrands_sync_transport::{fake::FakeTransport, SyncTransport};

    let make_keys = |db: &Database| {
        let device_id = {
            let mut connection = db.test_connection().unwrap();
            let tx = connection.transaction().unwrap();
            let id = crate::db::replicated_sync::ensure_space_and_device(&tx).unwrap();
            tx.commit().unwrap();
            id
        };
        let signing_key = HybridSigningKey::generate();
        db.trust_device_public_key(&device_id, &signing_key.verifying_key())
            .unwrap();
        LocalKeys {
            signing_key,
            k_epoch: [9u8; 32],
            key_epoch: 0,
            earlier_epoch_keys: BTreeMap::new(),
            device_id: EnvelopeDeviceId::from_bytes(device_id),
            sync_space_id: crate::replicated_sync::SPACE_ID.as_bytes().to_vec(),
        }
    };

    let transport: Arc<dyn SyncTransport> = Arc::new(FakeTransport::new("shared-snooze-test"));
    let transports = vec![transport];

    let peer_a = Arc::new(Database::open_memory());
    peer_a.adopt_account("work@example.com").unwrap();
    peer_a.set_beta_features_enabled(true).unwrap();
    let peer_b = Arc::new(Database::open_memory());
    peer_b.adopt_account("work@example.com").unwrap();
    peer_b.set_beta_features_enabled(true).unwrap();

    let keys_a = make_keys(&peer_a);
    let keys_b = make_keys(&peer_b);
    peer_a
        .trust_device_public_key(
            keys_b.device_id.as_bytes(),
            &keys_b.signing_key.verifying_key(),
        )
        .unwrap();
    peer_b
        .trust_device_public_key(
            keys_a.device_id.as_bytes(),
            &keys_a.signing_key.verifying_key(),
        )
        .unwrap();

    let id = "work@example.com:gmail-thread".to_string();
    let initial = ContractProvider::normal();
    sync_with(&peer_a, "work@example.com", &initial)
        .await
        .unwrap();
    sync_with(&peer_b, "work@example.com", &initial)
        .await
        .unwrap();

    // Peer B originally ingested the archived thread while the snooze was
    // active, then went offline before Peer A woke and cancelled it.
    let mut archived_msg = ContractProvider::message();
    archived_msg.label_ids = vec![];
    let archived_provider = ContractProvider {
        thread_messages: Some(vec![archived_msg.clone()]),
        ..ContractProvider::normal()
    };
    ingest_threads(
        &peer_b,
        "work@example.com",
        &archived_provider,
        vec!["gmail-thread".into()],
    )
    .await
    .unwrap();
    assert!(peer_b.get_thread(&id).unwrap().thread.archived);

    // Snooze on Peer A and replicate to Peer B, then mark overdue locally on Peer B.
    let mut record = peer_a
        .snooze_threads(&[id.clone()], "2099-01-01T09:00:00Z")
        .unwrap()
        .remove(0);
    record.until = "2000-01-01T09:00:00Z".into();
    peer_b.upsert_synced_snooze(&record).unwrap();
    // Drain Peer A's initial archive mutation so we measure only wake behavior.
    let _ = peer_a.claim_mutations("work@example.com", 10).unwrap();
    let _ = peer_b.claim_mutations("work@example.com", 10).unwrap();
    assert!(peer_b
        .has_due_snoozes("work@example.com", chrono::Utc::now())
        .unwrap());

    // Peer A archives (cancels) and pushes its snapshot to the shared transport.
    peer_a
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: id.clone(),
                value: true,
            }],
            None,
        )
        .unwrap();
    push_local_state(&peer_a, &keys_a, &transports)
        .await
        .unwrap();

    // Peer B runs sync_active_with with a ReplicatedSync hook that pulls from
    // the shared transport before waking due snoozes.
    let pull_db = peer_b.clone();
    let pull_transports = transports.clone();
    let replicated = ReplicatedSync::new(peer_b.clone()).with_test_sync_once(Arc::new(move || {
        let db = pull_db.clone();
        let keys = LocalKeys {
            signing_key: keys_b.signing_key.clone(),
            k_epoch: keys_b.k_epoch,
            key_epoch: keys_b.key_epoch,
            earlier_epoch_keys: keys_b.earlier_epoch_keys.clone(),
            device_id: keys_b.device_id,
            sync_space_id: keys_b.sync_space_id.clone(),
        };
        let transports = pull_transports.clone();
        Box::pin(async move {
            pull_from_transports(&db, &keys, &transports).await?;
            Ok(())
        })
    }));

    let provider = ContractProvider {
        thread_messages: Some(vec![archived_msg]),
        ..ContractProvider::normal()
    };
    sync_active_with(
        &peer_b,
        "work@example.com",
        &provider,
        SyncScope::Inbox,
        Some(&replicated),
    )
    .await
    .unwrap();

    let saved = peer_b
        .list_snooze_records(Some("work@example.com"))
        .unwrap()
        .remove(0);
    assert_eq!(saved.state, "cancelled");
    assert!(peer_b.get_thread(&id).unwrap().thread.archived);
    assert_eq!(provider.modifies.load(Ordering::SeqCst), 0);
}
