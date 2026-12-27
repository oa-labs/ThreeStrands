//! Single-instance guard and second-launch forwarding without
//! `tauri-plugin-single-instance`, whose zbus dependency on Linux pulled
//! RUSTSEC-2026-0724 into `Cargo.lock`.
//!
//! - Linux uses a per-user file lock (released by the kernel on exit or crash)
//!   plus a Unix domain socket carrying the second launch's cwd and arguments.
//! - Windows uses the same named mutex + `WM_COPYDATA` protocol as
//!   `tauri-plugin-single-instance` 2.5, so forwarding still works across an
//!   upgrade between builds using the old plugin and this module.

// Unix only, never bare `test`: Windows `cargo test` also sets `cfg(test)`,
// where std::os::unix and the unix-only `libc` dependency do not exist.
// macOS unit tests exercise unix.rs because macOS is unix.
#[cfg(unix)]
mod unix;
#[cfg(target_os = "windows")]
mod windows;

/// Builds the single-instance plugin. Register it first, and only for the
/// default storage profile, so a second launch hands its link or file to the
/// running copy and exits before plugins or the database start.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn init<R, F>(callback: F) -> tauri::plugin::TauriPlugin<R>
where
    R: tauri::Runtime,
    F: Fn(&tauri::AppHandle<R>, Vec<String>, String) + Send + Sync + 'static,
{
    #[cfg(target_os = "linux")]
    {
        unix::init_linux(callback)
    }
    #[cfg(target_os = "windows")]
    {
        windows::init_windows(callback)
    }
}
