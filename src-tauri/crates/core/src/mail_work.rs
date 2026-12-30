//! Bounded blocking work for mail sync. Network waits stay on the async runtime.

use std::{future::Future, sync::Arc};
use tokio::{
    sync::{Mutex, OwnedMutexGuard, Semaphore},
    time::{error::Elapsed, Instant},
};

use crate::provider::{ProviderError, ProviderResult};

struct AccountWork {
    gate: Arc<OwnedMutexGuard<()>>,
    slots: Arc<Semaphore>,
}

tokio::task_local! {
    static ACCOUNT_WORK: AccountWork;
    static DEADLINE_JOB: Arc<Mutex<()>>;
    static STORAGE_GUARD: Arc<dyn Send + Sync>;
}

/// A started blocking job holds the account gate even if its awaiting future
/// is dropped. Retirement and the next Inbox/folder run wait for that job.
pub async fn with_account_gate<T>(
    gate: OwnedMutexGuard<()>,
    slots: Arc<Semaphore>,
    work: impl Future<Output = T>,
) -> T {
    ACCOUNT_WORK
        .scope(
            AccountWork {
                gate: Arc::new(gate),
                slots,
            },
            work,
        )
        .await
}

/// The async operation and its blocking segments share the same guard.
pub async fn with_storage_guard<T>(
    guard: impl Send + Sync + 'static,
    work: impl Future<Output = T>,
) -> T {
    let parent = current_storage_guard();
    STORAGE_GUARD.scope(Arc::new((guard, parent)), work).await
}

pub(crate) fn current_storage_guard() -> Option<Arc<dyn Send + Sync>> {
    STORAGE_GUARD.try_with(Arc::clone).ok()
}

pub(crate) async fn storage_guards() -> (Option<Arc<dyn Send + Sync>>, Option<OwnedMutexGuard<()>>)
{
    let guard = current_storage_guard();
    let deadline = match DEADLINE_JOB.try_with(Arc::clone) {
        Ok(job) => Some(job.lock_owned().await),
        Err(_) => None,
    };
    (guard, deadline)
}

pub async fn run<T: Send + 'static>(
    work: impl FnOnce() -> ProviderResult<T> + Send + 'static,
) -> ProviderResult<T> {
    let account = match ACCOUNT_WORK.try_with(|scope| (scope.gate.clone(), scope.slots.clone())) {
        Ok((gate, slots)) => {
            let slot = slots
                .acquire_owned()
                .await
                .expect("mail semaphore is never closed");
            Some((gate, slot))
        }
        Err(_) => None,
    };
    let guards = storage_guards().await;
    let job = tokio::task::spawn_blocking(move || {
        let (_account, _guards) = (account, guards);
        work()
    });
    // On cancellation a queued job can be removed. Tokio lets a started
    // blocking job finish, with its scope guards still held by that job.
    let _abort_if_queued = AbortIfQueued(job.abort_handle());
    job.await.map_err(|error| {
        ProviderError::Other(format!("Mail worker stopped unexpectedly: {error}"))
    })?
}

pub(crate) struct AbortIfQueued(pub(crate) tokio::task::AbortHandle);

impl Drop for AbortIfQueued {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Apply a deadline to network I/O and queued jobs. If work already entered
/// a blocking section, wait for it before the caller reads its results or
/// continues the same account run.
pub async fn timeout_at<T>(deadline: Instant, work: impl Future<Output = T>) -> Result<T, Elapsed> {
    let job = Arc::new(Mutex::new(()));
    let result = DEADLINE_JOB
        .scope(job.clone(), tokio::time::timeout_at(deadline, work))
        .await;
    if result.is_err() {
        let _finished = job.lock().await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn database_job_keeps_the_round_guard_after_caller_cancellation() {
        let gate = Arc::new(Mutex::new(()));
        let guard = gate.clone().lock_owned().await;
        let (started, entered) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let caller = tokio::spawn(with_storage_guard(
            guard,
            crate::run_database_task(move || {
                started.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok::<_, String>(())
            }),
        ));
        entered.await.unwrap();
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        assert!(gate.try_lock().is_err());
        release.send(()).unwrap();
        let _next = tokio::time::timeout(Duration::from_secs(1), gate.lock())
            .await
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_deadline_waits_for_a_started_job_before_the_caller_can_continue() {
        let (started, entered) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let (dropped, cancelled) = tokio::sync::oneshot::channel();
        struct SignalOnDrop(Option<tokio::sync::oneshot::Sender<()>>);
        impl Drop for SignalOnDrop {
            fn drop(&mut self) {
                let _ = self.0.take().unwrap().send(());
            }
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let timed = tokio::spawn(timeout_at(deadline, async move {
            let _signal = SignalOnDrop(Some(dropped));
            run(move || {
                started.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(())
            })
            .await
        }));
        entered.await.unwrap();
        tokio::time::advance(Duration::from_secs(10)).await;
        cancelled.await.unwrap();
        assert!(!timed.is_finished());
        release.send(()).unwrap();
        assert!(timed.await.unwrap().is_err());
    }
}
