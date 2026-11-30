//! Suppresses IDLE notifications that only echo the client's own writes.
//!
//! When the client STOREs, MOVEs or APPENDs over its command connection, the
//! server tells the IDLE connection about it, and the resulting INBOX check
//! finds nothing the client did not already know. This filter holds such an
//! echo back. After [`SELF_ECHO_DEBOUNCE`] it is forwarded only if no INBOX
//! examine began after the echo arrived: an examine that started later already
//! observed the state the echo announced. A hint is therefore only ever
//! dropped when a later sweep covers it.

use std::sync::{Arc, Mutex};

use tokio::time::Instant;

use crate::provider::InboxWatch;

use super::super::connection::CommandActivity;
use super::super::policy::{SELF_ECHO_DEBOUNCE, SELF_ECHO_WINDOW};

#[derive(Default)]
struct Pending {
    /// A deferral task is waiting; later echoes only update `latest`.
    active: bool,
    /// When the most recent echo arrived.
    latest: Option<Instant>,
}

/// Wrap `watch` so `changed` notifications that follow a write too closely are
/// deferred as described in the module docs. `idle_started` is never filtered.
pub(super) fn filter_self_echo(watch: InboxWatch, activity: Arc<CommandActivity>) -> InboxWatch {
    let pending = Arc::new(Mutex::new(Pending::default()));
    watch.map_changed(move |forward| {
        Arc::new(move || {
            let now = Instant::now();
            let recent = activity
                .last_write_at()
                .is_some_and(|write| now.saturating_duration_since(write) < SELF_ECHO_WINDOW);
            let runtime = tokio::runtime::Handle::try_current();
            let (true, Ok(runtime)) = (recent, runtime) else {
                forward();
                return;
            };
            {
                let mut state = pending.lock().unwrap_or_else(|e| e.into_inner());
                state.latest = Some(now);
                if state.active {
                    return;
                }
                state.active = true;
            }
            let (forward, activity, pending) = (forward.clone(), activity.clone(), pending.clone());
            runtime.spawn(async move {
                // Wait until the write burst has been quiet for the debounce.
                while let Some(write) = activity.last_write_at() {
                    let due = write + SELF_ECHO_DEBOUNCE;
                    if Instant::now() >= due {
                        break;
                    }
                    tokio::time::sleep_until(due).await;
                }
                // Clear `active` under the same lock `latest` is read under, so
                // an echo arriving now either counts here or starts a new wait.
                let echoed = {
                    let mut state = pending.lock().unwrap_or_else(|e| e.into_inner());
                    state.active = false;
                    state.latest.take()
                };
                let swept = matches!(
                    (activity.last_inbox_examine_at(), echoed),
                    (Some(examined), Some(echoed)) if examined > echoed
                );
                if !swept {
                    forward();
                }
            });
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn counted() -> (InboxWatch, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let started = Arc::new(AtomicUsize::new(0));
        let changed = Arc::new(AtomicUsize::new(0));
        let (s, c) = (started.clone(), changed.clone());
        let watch = InboxWatch::new(
            Arc::new(move || {
                s.fetch_add(1, Ordering::SeqCst);
            }),
            Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
        );
        (watch, started, changed)
    }

    #[tokio::test(start_paused = true)]
    async fn a_notification_without_a_recent_write_forwards_immediately() {
        let activity = Arc::new(CommandActivity::default());
        let (watch, started, changed) = counted();
        let watch = filter_self_echo(watch, activity.clone());
        watch.changed();
        assert_eq!(changed.load(Ordering::SeqCst), 1);
        // A write long enough ago is not an echo candidate either.
        activity.write_touched();
        tokio::time::sleep(SELF_ECHO_WINDOW + Duration::from_millis(1)).await;
        watch.changed();
        assert_eq!(changed.load(Ordering::SeqCst), 2);
        watch.idle_started();
        assert_eq!(started.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn an_echo_is_deferred_and_forwarded_once_after_the_debounce() {
        let activity = Arc::new(CommandActivity::default());
        let (watch, started, changed) = counted();
        let watch = filter_self_echo(watch, activity.clone());
        activity.write_touched();
        tokio::time::sleep(Duration::from_secs(1)).await;
        for _ in 0..5 {
            watch.changed();
        }
        // idle_started is never filtered.
        watch.idle_started();
        assert_eq!(started.load(Ordering::SeqCst), 1);
        tokio::task::yield_now().await;
        assert_eq!(changed.load(Ordering::SeqCst), 0);
        // The write was 1s ago; the forward is due 20s after the write.
        tokio::time::sleep(SELF_ECHO_DEBOUNCE - Duration::from_secs(2)).await;
        assert_eq!(changed.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(changed.load(Ordering::SeqCst), 1, "coalesced into one hint");
    }

    #[tokio::test(start_paused = true)]
    async fn an_echo_is_dropped_when_an_inbox_sweep_began_after_it() {
        let activity = Arc::new(CommandActivity::default());
        let (watch, _started, changed) = counted();
        let watch = filter_self_echo(watch, activity.clone());
        activity.write_touched();
        tokio::time::sleep(Duration::from_secs(1)).await;
        watch.changed();
        tokio::time::sleep(Duration::from_secs(1)).await;
        activity.inbox_examined(Instant::now());
        tokio::time::sleep(SELF_ECHO_DEBOUNCE).await;
        assert_eq!(changed.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_sweep_before_the_echo_does_not_cover_it() {
        let activity = Arc::new(CommandActivity::default());
        let (watch, _started, changed) = counted();
        let watch = filter_self_echo(watch, activity.clone());
        activity.inbox_examined(Instant::now());
        tokio::time::sleep(Duration::from_secs(1)).await;
        activity.write_touched();
        tokio::time::sleep(Duration::from_secs(1)).await;
        watch.changed();
        tokio::time::sleep(SELF_ECHO_DEBOUNCE).await;
        assert_eq!(changed.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn further_writes_extend_the_wait_and_a_later_echo_is_not_lost() {
        let activity = Arc::new(CommandActivity::default());
        let (watch, _started, changed) = counted();
        let watch = filter_self_echo(watch, activity.clone());
        activity.write_touched();
        watch.changed();
        tokio::time::sleep(Duration::from_secs(15)).await;
        activity.write_touched(); // pushes the due time to t=35s
        tokio::time::sleep(Duration::from_secs(1)).await;
        watch.changed();
        // A sweep between the two echoes covers only the first.
        tokio::time::sleep(Duration::from_secs(1)).await;
        activity.inbox_examined(Instant::now());
        tokio::time::sleep(Duration::from_secs(1)).await;
        watch.changed();
        tokio::time::sleep(Duration::from_secs(25)).await;
        assert_eq!(changed.load(Ordering::SeqCst), 1);
    }
}
