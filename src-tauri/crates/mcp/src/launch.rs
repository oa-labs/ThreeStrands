//! Launcher for `threestrands mcp --launch` (`docs/mcp-server-design.md`).
//!
//! The helper starts ThreeStrands "the way the OS would" so the
//! single-instance plugin hands a second launch to the running copy
//! and the app never inherits the helper's stdio. The trait lets tests
//! use a fake that counts calls and creates the socket on demand; the
//! helper calls `launch` at most once per run and then waits up to
//! `policy::LAUNCH_TIMEOUT`.

use std::io;
#[cfg(test)]
use std::path::PathBuf;
#[cfg(test)]
use std::sync::Arc;

use async_trait::async_trait;

/// Starts the app without inheriting stdio.
#[async_trait]
pub trait Launcher: Send + Sync {
    async fn launch(&self) -> io::Result<()>;
}

/// OS-native launcher: LaunchServices on macOS, detached spawn elsewhere.
pub struct SystemLauncher {
    extra_args: Vec<String>,
}

impl SystemLauncher {
    pub fn with_args(extra_args: Vec<String>) -> Self {
        Self { extra_args }
    }
}

#[async_trait]
impl Launcher for SystemLauncher {
    async fn launch(&self) -> io::Result<()> {
        #[cfg(target_os = "macos")]
        {
            // `open -g` launches in the background without stealing focus;
            // `-b app.threestrands.mail` names the bundle.
            let mut command = std::process::Command::new("open");
            command.args(["-g", "-b", "app.threestrands.mail"]);
            if !self.extra_args.is_empty() {
                command.arg("--args");
                command.args(&self.extra_args);
            }
            command
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let exe = std::env::current_exe()?;
            // Detached spawn: stdio is not inherited and the child
            // survives the helper. `setsid` would put it in its own
            // session but needs `libc`; a plain detached spawn is enough
            // for the single-instance plugin to forward to the running copy.
            let mut command = std::process::Command::new(exe);
            command
                .args(&self.extra_args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            Ok(())
        }
    }
}

/// Returns the launcher for the current platform.
#[allow(dead_code)]
pub fn default_launcher() -> SystemLauncher {
    SystemLauncher::with_args(Vec::new())
}

/// Test launcher: counts calls and optionally creates a file on launch.
#[cfg(test)]
pub struct FakeLauncher {
    pub count: Arc<std::sync::Mutex<usize>>,
    pub on_launch: Option<PathBuf>,
    pub fail: Option<io::ErrorKind>,
}

#[cfg(test)]
impl FakeLauncher {
    pub fn new() -> Self {
        Self {
            count: Arc::new(std::sync::Mutex::new(0)),
            on_launch: None,
            fail: None,
        }
    }

    pub fn with_failure(kind: io::ErrorKind) -> Self {
        Self {
            count: Arc::new(std::sync::Mutex::new(0)),
            on_launch: None,
            fail: Some(kind),
        }
    }

    pub fn call_count(&self) -> usize {
        *self.count.lock().unwrap()
    }
}

#[cfg(test)]
#[async_trait]
impl Launcher for FakeLauncher {
    async fn launch(&self) -> io::Result<()> {
        let mut guard = self.count.lock().unwrap();
        *guard += 1;
        if let Some(kind) = self.fail {
            return Err(io::Error::from(kind));
        }
        if let Some(path) = &self.on_launch {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(path, b"")?;
        }
        Ok(())
    }
}

/// How a `--launch` attempt ended, so the helper can answer the
/// client's `initialize` with the right phrase: the host is
/// listening, the launcher failed, or the wait ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchOutcome {
    Connected,
    LaunchFailed,
    TimedOut,
}

/// Starts the app at most once, then waits for the host to listen.
///
/// A launcher error is a `LaunchFailed` immediately — there is
/// nothing to wait for. Otherwise the poll keeps trying until
/// `timeout` elapses; it never returns early on failure, so
/// `launch_timed_out` governs the give-up moment. The probe is a
/// plain connect: on success the helper connects again for the pipe.
pub async fn launch_and_wait_for_socket<L: Launcher>(
    endpoint: impl AsRef<std::ffi::OsStr>,
    launcher: &L,
    timeout: std::time::Duration,
) -> LaunchOutcome {
    // At most once per run.
    if launcher.launch().await.is_err() {
        return LaunchOutcome::LaunchFailed;
    }
    let start = std::time::Instant::now();
    loop {
        if crate::mcp::transport::connect(endpoint.as_ref())
            .await
            .is_ok()
        {
            return LaunchOutcome::Connected;
        }
        let elapsed = start.elapsed();
        if crate::mcp::policy::launch_timed_out(elapsed) {
            return LaunchOutcome::TimedOut;
        }
        // Poll interval; the final sleep is capped to the remaining time
        // so we give up at the limit, not after it by a whole interval.
        let remaining = timeout.saturating_sub(elapsed);
        let sleep_ms = remaining.min(std::time::Duration::from_millis(50));
        if sleep_ms.is_zero() {
            return LaunchOutcome::TimedOut;
        }
        tokio::time::sleep(sleep_ms).await;
        // Re-check after sleep so a host that raced in still counts.
        if crate::mcp::transport::connect(endpoint.as_ref())
            .await
            .is_ok()
        {
            return LaunchOutcome::Connected;
        }
        if crate::mcp::policy::launch_timed_out(start.elapsed()) {
            return LaunchOutcome::TimedOut;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn temp_socket_path(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "{}-{}-{}",
            prefix,
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("mcp.sock")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fake_launcher_is_counted_and_at_most_once_per_wait() {
        let path = temp_socket_path("fake-once");
        let _ = std::fs::remove_file(&path);
        let launcher = FakeLauncher::new();
        let count = launcher.count.clone();
        // No socket is created; wait must still time out at the limit.
        let start = Instant::now();
        let outcome =
            launch_and_wait_for_socket(&path, &launcher, Duration::from_millis(200)).await;
        let elapsed = start.elapsed();
        assert_eq!(outcome, LaunchOutcome::TimedOut);
        assert_eq!(*count.lock().unwrap(), 1, "launched once");
        assert!(
            elapsed >= Duration::from_millis(200),
            "gave up too early: {elapsed:?}"
        );
        // A second wait is a second helper run; it may launch again.
        let launcher2 = FakeLauncher::new();
        let _ = launch_and_wait_for_socket(&path, &launcher2, Duration::from_millis(100)).await;
        assert_eq!(launcher2.call_count(), 1);
    }

    // A unix socket stands in for the host; on Windows the host binds
    // a fixed per-user pipe name a test can't claim without clashing.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn fake_launcher_successful_wait_returns_before_timeout() {
        let dir = std::env::temp_dir().join(format!(
            "fake-late-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let socket_path = dir.join("mcp.sock");
        let _ = std::fs::remove_file(&socket_path);
        // A launcher that succeeds without touching the socket path; a
        // real listener is already bound, so the connect probe succeeds.
        let launcher = FakeLauncher::new();
        let listener = tokio::net::UnixListener::bind(&socket_path).unwrap();
        let start = Instant::now();
        let outcome =
            launch_and_wait_for_socket(&socket_path, &launcher, Duration::from_secs(2)).await;
        assert_eq!(outcome, LaunchOutcome::Connected);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(launcher.call_count(), 1);
        drop(listener);
        let _ = std::fs::remove_file(&socket_path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failing_launcher_reports_launch_failed_without_waiting() {
        let path = temp_socket_path("fake-fail");
        let _ = std::fs::remove_file(&path);
        let launcher = FakeLauncher::with_failure(io::ErrorKind::PermissionDenied);
        let start = Instant::now();
        let outcome =
            launch_and_wait_for_socket(&path, &launcher, Duration::from_millis(150)).await;
        assert_eq!(outcome, LaunchOutcome::LaunchFailed);
        assert_eq!(launcher.call_count(), 1);
        assert!(
            start.elapsed() < Duration::from_millis(150),
            "a failed launch has nothing to wait for"
        );
    }
}
