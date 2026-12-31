//! Multi-profile support: CLI/env resolution, `profiles.json` registry,
//! per-profile locking, keychain cleanup, and launching/switching instances.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::profile_cleanup::{
    collect_profile_account_emails, collect_profile_keychain_entries,
};
use crate::keychain::{self, KeychainDomain, KeychainScope};

pub const DEFAULT_PROFILE_ID: &str = "default";
pub const DEFAULT_PROFILE_NAME: &str = "Default";
const REGISTRY_VERSION: u32 = 1;
const REGISTRY_FILENAME: &str = "profiles.json";
const LOCK_FILENAME: &str = ".profile.lock";
const DB_FILENAME: &str = "threestrands.sqlite";
const MAX_PROFILE_NAME_CHARS: usize = 60;
const ENV_PROFILE: &str = "THREESTRANDS_PROFILE";
const ENV_PROFILE_DIR: &str = "THREESTRANDS_PROFILE_DIR";

/// Raw selection requested via CLI flags or environment variables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliProfileSelection {
    Named(String),
    Dir(PathBuf),
}

/// One persisted entry in `<base_data_dir>/profiles.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileRecord {
    pub id: String,
    pub name: String,
    /// `None` uses the standard path (`<base_data_dir>` for `default`,
    /// `<base_data_dir>/profiles/<id>` for named profiles).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub created_at: String,
}

/// Persisted registry stored at `<base_data_dir>/profiles.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileRegistry {
    pub version: u32,
    pub default_profile_id: String,
    pub profiles: Vec<ProfileRecord>,
}

/// Resolved profile active for the running process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveProfile {
    pub id: String,
    pub name: String,
    pub base_data_dir: PathBuf,
    pub data_dir: PathBuf,
    pub keychain_scope: KeychainScope,
    /// `true` only for the built-in `"default"` profile, which keeps legacy
    /// paths (`threestrands.sqlite`, `window-state.json`, default log file)
    /// and permits the one-time `localStorage` → SQLite migration.
    pub is_default_storage: bool,
    /// `true` when launched via an ad-hoc `--profile-dir` not registered in
    /// `profiles.json`.
    pub is_custom_dir: bool,
}

/// Frontend-facing summary of one profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_active: bool,
    pub is_default: bool,
    pub is_builtin_default: bool,
    pub created_at: String,
    pub is_open: bool,
    /// RFC 3339 UTC, or `None` when no profile file exists yet.
    pub last_used_at: Option<String>,
    pub mail_accounts: Vec<String>,
    pub calendar_accounts: Vec<String>,
}

/// Snapshot returned to **Settings → App Profiles**.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilesSnapshot {
    pub active_profile_id: String,
    pub active_profile_name: String,
    pub active_data_dir: String,
    pub is_custom_dir: bool,
    pub default_profile_id: String,
    pub profiles: Vec<ProfileSummary>,
}

/// Exclusive advisory lock preventing two processes from opening the same
/// profile database simultaneously.
#[derive(Debug)]
pub struct ProfileLock {
    _file: File,
}

impl ProfileLock {
    /// Creates `data_dir` (owner-only on Unix) and acquires a non-blocking
    /// exclusive lock on `<data_dir>/.profile.lock`.
    // Desktop start-up goes through `CoreRuntime`, which stamps its
    // mode; this plain form remains for callers that do not name one.
    #[allow(dead_code)]
    pub fn acquire(data_dir: &Path) -> Result<Self, String> {
        Self::acquire_for_mode(data_dir, "desktop")
    }

    /// Like [`Self::acquire`], stamping the lock file with `mode`
    /// (`"desktop"` or `"daemon"`) so a conflicting launch can report
    /// what currently owns the profile.
    pub fn acquire_for_mode(data_dir: &Path, mode: &str) -> Result<Self, String> {
        fs::create_dir_all(data_dir).map_err(|error| {
            format!(
                "Could not create profile directory {}: {error}",
                data_dir.display()
            )
        })?;
        crate::restrict_data_dir_to_owner(data_dir);
        let lock_path = data_dir.join(LOCK_FILENAME);
        let file = open_and_lock(&lock_path)?;
        stamp_lock_file(&file, mode);
        Ok(Self { _file: file })
    }
}

/// Rewrites the lock file after the lock is taken so its modification
/// time records when the profile was last opened. Best-effort: write
/// errors are ignored and never fail acquiring the lock.
fn stamp_lock_file(mut file: &File, mode: &str) {
    let _ = file.set_len(0);
    let _ = file.seek(SeekFrom::Start(0));
    let _ = file.write_all(format!("{}\n{}\n", std::process::id(), mode).as_bytes());
    let _ = file.flush();
    let _ = file.set_modified(std::time::SystemTime::now());
}

pub const LOCK_CONFLICT_DESKTOP: &str =
    "This profile is already open in another ThreeStrands window.";
pub const LOCK_CONFLICT_DAEMON: &str =
    "This profile is already open in a running ThreeStrands daemon.";

/// The conflict message for a lock another process holds, naming a
/// daemon holder when the stamped mode line says so. Best-effort: an
/// unreadable or legacy lock file (no mode line) reads as desktop.
fn lock_conflict_message(lock_path: &Path) -> String {
    match read_lock_mode(lock_path).as_deref() {
        Some("daemon") => LOCK_CONFLICT_DAEMON.into(),
        _ => LOCK_CONFLICT_DESKTOP.into(),
    }
}

/// The mode stamped on the second line of `.profile.lock`, if present.
fn read_lock_mode(lock_path: &Path) -> Option<String> {
    let contents = fs::read_to_string(lock_path).ok()?;
    contents.lines().nth(1).map(|line| line.trim().to_string())
}

#[cfg(unix)]
fn open_and_lock(lock_path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|error| format!("Could not open profile lock: {error}"))?;
    lock_file_nonblocking(&file, lock_path)?;
    Ok(file)
}

#[cfg(unix)]
fn lock_file_nonblocking(file: &File, lock_path: &Path) -> Result<(), String> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `file.as_raw_fd()` is an open descriptor valid for the duration of the call.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.kind() == std::io::ErrorKind::WouldBlock || err.raw_os_error() == Some(libc::EWOULDBLOCK)
    {
        return Err(lock_conflict_message(lock_path));
    }
    Err(format!("Could not lock profile directory: {err}"))
}

#[cfg(windows)]
const FILE_SHARE_READ: u32 = 0x0000_0001;
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

#[cfg(windows)]
fn open_and_lock(lock_path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(FILE_SHARE_READ)
        .open(lock_path)
        .map_err(|error| {
            if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
                lock_conflict_message(lock_path)
            } else {
                format!("Could not open profile lock: {error}")
            }
        })
}

#[cfg(not(any(unix, windows)))]
fn open_and_lock(lock_path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|error| format!("Could not open profile lock: {error}"))
}

#[cfg(not(any(unix, windows)))]
fn lock_file_nonblocking(_file: &File, _lock_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Returns `true` if another process currently holds `.profile.lock` in `data_dir`.
#[cfg(windows)]
pub fn is_profile_locked(data_dir: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    let lock_path = data_dir.join(LOCK_FILENAME);
    if !lock_path.exists() {
        return false;
    }
    match OpenOptions::new()
        .write(true)
        .share_mode(FILE_SHARE_READ)
        .open(&lock_path)
    {
        Ok(_) => false,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

#[cfg(not(windows))]
pub fn is_profile_locked(data_dir: &Path) -> bool {
    let lock_path = data_dir.join(LOCK_FILENAME);
    if !lock_path.exists() {
        return false;
    }
    let Ok(file) = OpenOptions::new().read(true).write(true).open(&lock_path) else {
        return true;
    };
    lock_file_nonblocking(&file, &lock_path).is_err()
}

/// Read-only details about one profile, gathered without opening the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileDetails {
    pub is_open: bool,
    /// RFC 3339 UTC, or `None` when no profile file exists yet.
    pub last_used_at: Option<String>,
    pub mail_accounts: Vec<String>,
    pub calendar_accounts: Vec<String>,
}

/// Inspects `data_dir` without creating or modifying any file in it.
///
/// `is_open` is `true` when `is_active` (the profile this process is
/// running); otherwise it probes [`is_profile_locked`], which briefly
/// takes the profile lock to test it — acceptable for a read-only
/// listing. Account addresses come from a read-only open of the
/// profile database; a missing, unreadable, or corrupt database (or
/// missing tables) yields empty lists, never an error or a panic.
/// `last_used_at` is the newest modification time among the lock file,
/// the database, and its write-ahead log; the lock file is stamped on
/// acquire, so its time means "last opened". File contents are never
/// parsed for the timestamp.
pub fn inspect_profile(data_dir: &Path, is_active: bool) -> ProfileDetails {
    let is_open = is_active || is_profile_locked(data_dir);
    let (mail_accounts, calendar_accounts) =
        collect_profile_account_emails(&data_dir.join(DB_FILENAME));
    ProfileDetails {
        is_open,
        last_used_at: last_used_at(data_dir),
        mail_accounts,
        calendar_accounts,
    }
}

fn last_used_at(data_dir: &Path) -> Option<String> {
    let newest = [LOCK_FILENAME, DB_FILENAME, "threestrands.sqlite-wal"]
        .iter()
        .filter_map(|name| {
            fs::metadata(data_dir.join(name))
                .ok()
                .and_then(|metadata| metadata.modified().ok())
        })
        .max()?;
    Some(DateTime::<Utc>::from(newest).to_rfc3339_opts(SecondsFormat::Secs, true))
}

/// Returns the default base application data directory (`app.threestrands.mail`),
/// respecting `THREESTRANDS_DATA_DIR` so tests can point the host and helper at
/// a temp dir without a Tauri app. Otherwise mirrors Tauri's `app_data_dir`.
pub fn default_base_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("THREESTRANDS_DATA_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    const BUNDLE_ID: &str = "app.threestrands.mail";
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = home_dir() {
            return home
                .join("Library")
                .join("Application Support")
                .join(BUNDLE_ID);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join(BUNDLE_ID);
            }
        }
        if let Some(home) = home_dir() {
            return home.join(".local/share").join(BUNDLE_ID);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.is_empty() {
                return PathBuf::from(appdata).join(BUNDLE_ID);
            }
        }
        if let Some(home) = home_dir() {
            return home.join("AppData").join("Roaming").join(BUNDLE_ID);
        }
    }
    // Last resort keeps host and helper agreeing even without a config.
    std::env::temp_dir()
        .join("threestrands-data")
        .join(BUNDLE_ID)
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

impl Default for ProfileRegistry {
    fn default() -> Self {
        Self {
            version: REGISTRY_VERSION,
            default_profile_id: DEFAULT_PROFILE_ID.to_string(),
            profiles: vec![default_profile_record()],
        }
    }
}

fn default_profile_record() -> ProfileRecord {
    ProfileRecord {
        id: DEFAULT_PROFILE_ID.to_string(),
        name: DEFAULT_PROFILE_NAME.to_string(),
        path: None,
        created_at: String::new(),
    }
}

impl ActiveProfile {
    pub fn window_title(&self) -> String {
        if self.is_default_storage {
            "ThreeStrands".to_string()
        } else {
            format!("ThreeStrands — {}", self.name)
        }
    }

    pub fn window_state_filename(&self) -> String {
        if self.is_default_storage {
            "window-state.json".to_string()
        } else {
            format!("window-state-{}.json", self.id)
        }
    }

    pub fn log_file_name(&self) -> Option<String> {
        if self.is_default_storage {
            None
        } else {
            Some(format!("ThreeStrands-{}", self.id))
        }
    }

    #[cfg(test)]
    pub fn launch_args(&self) -> Vec<String> {
        if self.is_custom_dir {
            vec![
                "--profile-dir".to_string(),
                self.data_dir.to_string_lossy().into_owned(),
            ]
        } else {
            vec!["--profile".to_string(), self.id.clone()]
        }
    }
}

/// Parses `--profile` / `--profile-dir` arguments from `args` (typically `std::env::args()`).
pub fn parse_cli_selection(args: &[String]) -> Result<Option<CliProfileSelection>, String> {
    let mut named: Option<String> = None;
    let mut dir: Option<PathBuf> = None;

    let mut index = 1;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            break;
        }
        if let Some(value) = arg.strip_prefix("--profile=") {
            if value.trim().is_empty() || value.contains('\0') {
                return Err("Invalid value for --profile".into());
            }
            named = Some(value.trim().to_string());
        } else if arg == "--profile" {
            let next = args
                .get(index + 1)
                .ok_or_else(|| "Missing value after --profile".to_string())?;
            if next.trim().is_empty() || next.contains('\0') {
                return Err("Invalid value for --profile".into());
            }
            named = Some(next.trim().to_string());
            index += 1;
        } else if let Some(value) = arg.strip_prefix("--profile-dir=") {
            if value.trim().is_empty() || value.contains('\0') {
                return Err("Invalid value for --profile-dir".into());
            }
            dir = Some(PathBuf::from(value.trim()));
        } else if arg == "--profile-dir" {
            let next = args
                .get(index + 1)
                .ok_or_else(|| "Missing value after --profile-dir".to_string())?;
            if next.trim().is_empty() || next.contains('\0') {
                return Err("Invalid value for --profile-dir".into());
            }
            dir = Some(PathBuf::from(next.trim()));
            index += 1;
        }
        index += 1;
    }

    match (named, dir) {
        (Some(_), Some(_)) => Err("Specify either --profile or --profile-dir, not both.".into()),
        (Some(name), None) => Ok(Some(CliProfileSelection::Named(name))),
        (None, Some(path)) => Ok(Some(CliProfileSelection::Dir(path))),
        (None, None) => Ok(None),
    }
}

/// Removes `--profile` and `--profile-dir` arguments (and their values) so
/// `launch_args` only inspects `mailto:` links and `.ics` files.
pub fn strip_profile_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.iter();
    if let Some(program) = iter.next() {
        out.push(program.clone());
    }
    while let Some(arg) = iter.next() {
        if arg == "--profile" || arg == "--profile-dir" {
            let _ = iter.next();
            continue;
        }
        if arg.starts_with("--profile=") || arg.starts_with("--profile-dir=") {
            continue;
        }
        out.push(arg.clone());
    }
    out
}

fn selection_from_env() -> Result<Option<CliProfileSelection>, String> {
    let dir = std::env::var(ENV_PROFILE_DIR)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let named = std::env::var(ENV_PROFILE)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    match (named, dir) {
        (_, Some(path)) if path.contains('\0') => {
            Err(format!("Invalid value in {ENV_PROFILE_DIR}"))
        }
        (Some(name), _) if name.contains('\0') => Err(format!("Invalid value in {ENV_PROFILE}")),
        (_, Some(path)) => Ok(Some(CliProfileSelection::Dir(PathBuf::from(path)))),
        (Some(name), None) => Ok(Some(CliProfileSelection::Named(name))),
        (None, None) => Ok(None),
    }
}

/// Validates and normalizes a user-facing profile name.
pub fn validate_profile_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Enter a profile name.".into());
    }
    if trimmed.chars().count() > MAX_PROFILE_NAME_CHARS {
        return Err(format!(
            "Profile name must be at most {MAX_PROFILE_NAME_CHARS} characters."
        ));
    }
    if trimmed.chars().any(|ch| ch.is_control()) {
        return Err("Profile name cannot contain control characters.".into());
    }
    Ok(trimmed.to_string())
}

/// Converts a display name into a valid, unique keychain/directory slug that
/// satisfies `KeychainScope::profile` (`[a-z0-9][a-z0-9_-]*`, len <= 32, != `"default"`).
pub fn slugify_profile_name(name: &str, taken: &HashSet<String>) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            slug.push(lower);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() || slug == DEFAULT_PROFILE_ID {
        slug = "profile".to_string();
    }
    // Leave room for a dedup suffix such as `-99`.
    let base: String = slug.chars().take(24).collect();
    let base = base.trim_end_matches('-');
    let base = if base.is_empty() || base == DEFAULT_PROFILE_ID {
        "profile"
    } else {
        base
    };
    if !taken.contains(base) {
        return base.to_string();
    }
    for index in 2..10_000 {
        let candidate = format!("{base}-{index}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    format!("profile-{}", uuid::Uuid::new_v4().simple())
        .chars()
        .take(32)
        .collect()
}

/// Lexical path normalization so relative/`.`/`..` components compare reliably
/// even before a directory exists on disk.
fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn absolutize_path(path: &Path) -> Result<PathBuf, String> {
    let raw = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| format!("Unable to resolve current directory: {error}"))?
            .join(path)
    };
    Ok(normalize_path(&raw))
}

fn dir_hash_profile_id(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    format!("dir-{hex}")
}

fn registry_path(base_data_dir: &Path) -> PathBuf {
    base_data_dir.join(REGISTRY_FILENAME)
}

pub fn profile_data_dir(base_data_dir: &Path, record: &ProfileRecord) -> PathBuf {
    if record.id == DEFAULT_PROFILE_ID {
        return base_data_dir.to_path_buf();
    }
    match &record.path {
        Some(custom) if !custom.trim().is_empty() => PathBuf::from(custom),
        _ => base_data_dir.join("profiles").join(&record.id),
    }
}

pub fn load_registry(base_data_dir: &Path) -> Result<ProfileRegistry, String> {
    let path = registry_path(base_data_dir);
    if !path.exists() {
        return Ok(ProfileRegistry::default());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let mut parsed: ProfileRegistry = serde_json::from_str(&raw)
        .map_err(|error| format!("Could not parse {}: {error}", path.display()))?;
    if parsed.version != REGISTRY_VERSION {
        return Err(format!(
            "Unsupported profile registry version {} in {}",
            parsed.version,
            path.display()
        ));
    }
    ensure_default_entry(&mut parsed);
    Ok(parsed)
}

fn ensure_default_entry(registry: &mut ProfileRegistry) {
    if !registry
        .profiles
        .iter()
        .any(|profile| profile.id == DEFAULT_PROFILE_ID)
    {
        registry.profiles.insert(0, default_profile_record());
    }
    if !registry
        .profiles
        .iter()
        .any(|profile| profile.id == registry.default_profile_id)
    {
        registry.default_profile_id = DEFAULT_PROFILE_ID.to_string();
    }
}

fn save_registry(base_data_dir: &Path, registry: &ProfileRegistry) -> Result<(), String> {
    fs::create_dir_all(base_data_dir)
        .map_err(|error| format!("Could not create {}: {error}", base_data_dir.display()))?;
    crate::restrict_data_dir_to_owner(base_data_dir);

    let path = registry_path(base_data_dir);
    let tmp = base_data_dir.join(format!("{REGISTRY_FILENAME}.tmp"));
    let json = serde_json::to_string_pretty(registry)
        .map_err(|error| format!("Could not serialize profile registry: {error}"))?;
    fs::write(&tmp, format!("{json}\n"))
        .map_err(|error| format!("Could not write {}: {error}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path)
        .map_err(|error| format!("Could not update {}: {error}", path.display()))?;
    Ok(())
}

fn validate_custom_dir(
    base_data_dir: &Path,
    candidate: &Path,
    existing: &[ProfileRecord],
) -> Result<PathBuf, String> {
    if !candidate.is_absolute() {
        return Err("Profile folder path must be an absolute path.".into());
    }
    let candidate_str = candidate.to_string_lossy();
    if candidate_str.contains('\0') {
        return Err("Profile folder path contains an invalid character.".into());
    }
    let normalized = normalize_path(candidate);
    let base_norm = normalize_path(base_data_dir);
    let profiles_root = base_norm.join("profiles");

    if normalized == base_norm || normalized == profiles_root {
        return Err("Choose a folder outside ThreeStrands' main data directory.".into());
    }
    if normalized.starts_with(&profiles_root) || base_norm.starts_with(&normalized) {
        return Err("Choose a folder that does not overlap the main data directory.".into());
    }
    for record in existing {
        let existing_dir = normalize_path(&profile_data_dir(base_data_dir, record));
        if record.id != DEFAULT_PROFILE_ID
            && (normalized == existing_dir
                || normalized.starts_with(&existing_dir)
                || existing_dir.starts_with(&normalized))
        {
            return Err(format!(
                "That folder overlaps existing profile \"{}\".",
                record.name
            ));
        }
    }
    Ok(normalized)
}

fn active_from_record(
    base_data_dir: &Path,
    record: &ProfileRecord,
) -> Result<ActiveProfile, String> {
    if record.id == DEFAULT_PROFILE_ID {
        return Ok(ActiveProfile {
            id: DEFAULT_PROFILE_ID.to_string(),
            name: record.name.clone(),
            base_data_dir: base_data_dir.to_path_buf(),
            data_dir: base_data_dir.to_path_buf(),
            keychain_scope: KeychainScope::Default,
            is_default_storage: true,
            is_custom_dir: false,
        });
    }
    let scope = KeychainScope::profile(&record.id)?;
    Ok(ActiveProfile {
        id: record.id.clone(),
        name: record.name.clone(),
        base_data_dir: base_data_dir.to_path_buf(),
        data_dir: profile_data_dir(base_data_dir, record),
        keychain_scope: scope,
        is_default_storage: false,
        is_custom_dir: false,
    })
}

/// Resolves which profile this process should run against (before plugins/DB start).
pub fn resolve_startup_profile(
    base_data_dir: &Path,
    args: &[String],
) -> Result<ActiveProfile, String> {
    let cli = parse_cli_selection(args)?;
    let selection = match cli {
        Some(sel) => Some(sel),
        None => selection_from_env()?,
    };
    resolve_selection(base_data_dir, selection)
}

/// Resolves an existing profile for the headless `daemon` and `token`
/// commands, which never open a window and never register a new profile:
/// an unknown named profile is refused (like `resolve_mcp_data_dir`),
/// while `--profile-dir` resolves ad hoc without being registered, and
/// no selection means the registry's default profile.
pub fn resolve_existing_profile(
    base_data_dir: &Path,
    args: &[String],
) -> Result<ActiveProfile, String> {
    let cli = parse_cli_selection(args)?;
    let selection = match cli {
        Some(sel) => Some(sel),
        None => selection_from_env()?,
    };
    match selection {
        None => {
            let registry = load_registry(base_data_dir).unwrap_or_default();
            let record = registry
                .profiles
                .iter()
                .find(|profile| profile.id == registry.default_profile_id)
                .cloned()
                .unwrap_or_else(default_profile_record);
            active_from_record(base_data_dir, &record)
        }
        Some(CliProfileSelection::Named(name)) if name.eq_ignore_ascii_case(DEFAULT_PROFILE_ID) => {
            resolve_selection(base_data_dir, Some(CliProfileSelection::Named(name)))
        }
        Some(CliProfileSelection::Named(name)) => {
            let registry = load_registry(base_data_dir)?;
            let found = find_by_id_or_name(&registry, &name).ok_or_else(|| {
                format!("Profile \"{name}\" does not exist. Open ThreeStrands with --profile \"{name}\" first.")
            })?;
            active_from_record(base_data_dir, found)
        }
        Some(CliProfileSelection::Dir(path)) => {
            resolve_selection(base_data_dir, Some(CliProfileSelection::Dir(path)))
        }
    }
}

/// Resolves the target data directory for `threestrands mcp` given CLI arguments.
pub fn resolve_mcp_data_dir(base_data_dir: &Path, args: &[String]) -> Result<PathBuf, String> {
    let cli = parse_cli_selection(args)?;
    let selection = match cli {
        Some(sel) => Some(sel),
        None => selection_from_env()?,
    };
    match selection {
        None => {
            let registry = load_registry(base_data_dir).unwrap_or_default();
            if let Some(record) = registry
                .profiles
                .iter()
                .find(|profile| profile.id == registry.default_profile_id)
            {
                return Ok(profile_data_dir(base_data_dir, record));
            }
            Ok(base_data_dir.to_path_buf())
        }
        Some(CliProfileSelection::Dir(path)) => absolutize_path(&path),
        Some(CliProfileSelection::Named(name)) => {
            if name.eq_ignore_ascii_case(DEFAULT_PROFILE_ID) {
                return Ok(base_data_dir.to_path_buf());
            }
            let registry = load_registry(base_data_dir)?;
            let found = find_by_id_or_name(&registry, &name).ok_or_else(|| {
                format!("Profile \"{name}\" does not exist. Open ThreeStrands with --profile \"{name}\" first.")
            })?;
            Ok(profile_data_dir(base_data_dir, found))
        }
    }
}

fn find_by_id_or_name<'a>(registry: &'a ProfileRegistry, query: &str) -> Option<&'a ProfileRecord> {
    registry
        .profiles
        .iter()
        .find(|profile| profile.id == query)
        .or_else(|| {
            registry
                .profiles
                .iter()
                .find(|profile| profile.name.eq_ignore_ascii_case(query))
        })
}

fn resolve_selection(
    base_data_dir: &Path,
    selection: Option<CliProfileSelection>,
) -> Result<ActiveProfile, String> {
    match selection {
        None => {
            let registry = match load_registry(base_data_dir) {
                Ok(registry) => registry,
                Err(error) => {
                    log::warn!(target: "profiles", "{error}; falling back to default profile");
                    ProfileRegistry::default()
                }
            };
            let record = registry
                .profiles
                .iter()
                .find(|profile| profile.id == registry.default_profile_id)
                .cloned()
                .unwrap_or_else(default_profile_record);
            active_from_record(base_data_dir, &record)
        }
        Some(CliProfileSelection::Named(name_or_id)) => {
            let mut registry = load_registry(base_data_dir)?;
            if name_or_id.eq_ignore_ascii_case(DEFAULT_PROFILE_ID) {
                let record = registry
                    .profiles
                    .iter()
                    .find(|profile| profile.id == DEFAULT_PROFILE_ID)
                    .cloned()
                    .unwrap_or_else(default_profile_record);
                return active_from_record(base_data_dir, &record);
            }
            if let Some(existing) = find_by_id_or_name(&registry, &name_or_id).cloned() {
                return active_from_record(base_data_dir, &existing);
            }
            // Auto-register a fresh named profile when launched with `--profile <name>`.
            let validated_name = validate_profile_name(&name_or_id)?;
            let taken: HashSet<String> = registry
                .profiles
                .iter()
                .map(|profile| profile.id.clone())
                .collect();
            let id = slugify_profile_name(&validated_name, &taken);
            let record = ProfileRecord {
                id,
                name: validated_name,
                path: None,
                created_at: Utc::now().to_rfc3339(),
            };
            registry.profiles.push(record.clone());
            save_registry(base_data_dir, &registry)?;
            active_from_record(base_data_dir, &record)
        }
        Some(CliProfileSelection::Dir(raw_path)) => {
            let abs_path = absolutize_path(&raw_path)?;
            let base_norm = normalize_path(base_data_dir);
            let registry = load_registry(base_data_dir).unwrap_or_default();
            if abs_path == base_norm {
                let record = registry
                    .profiles
                    .iter()
                    .find(|profile| profile.id == DEFAULT_PROFILE_ID)
                    .cloned()
                    .unwrap_or_else(default_profile_record);
                return active_from_record(base_data_dir, &record);
            }
            if let Some(existing) = registry.profiles.iter().find(|profile| {
                normalize_path(&profile_data_dir(base_data_dir, profile)) == abs_path
            }) {
                return active_from_record(base_data_dir, existing);
            }
            let id = dir_hash_profile_id(&abs_path);
            let name = abs_path
                .file_name()
                .and_then(|segment| segment.to_str())
                .map(str::trim)
                .filter(|segment| !segment.is_empty())
                .unwrap_or("Custom Profile")
                .to_string();
            let scope = KeychainScope::profile(&id)?;
            Ok(ActiveProfile {
                id,
                name,
                base_data_dir: base_data_dir.to_path_buf(),
                data_dir: abs_path,
                keychain_scope: scope,
                is_default_storage: false,
                is_custom_dir: true,
            })
        }
    }
}

/// Builds the UI snapshot of all registered profiles (plus an ad-hoc banner
/// entry if launched with an unregistered `--profile-dir`).
pub fn snapshot(active: &ActiveProfile) -> Result<ProfilesSnapshot, String> {
    let registry = load_registry(&active.base_data_dir)?;
    let profiles = registry
        .profiles
        .iter()
        .map(|record| {
            let data_dir = profile_data_dir(&active.base_data_dir, record);
            let is_active = !active.is_custom_dir && record.id == active.id;
            let details = inspect_profile(&data_dir, is_active);
            ProfileSummary {
                id: record.id.clone(),
                name: record.name.clone(),
                path: data_dir.to_string_lossy().into_owned(),
                is_active,
                is_default: record.id == registry.default_profile_id,
                is_builtin_default: record.id == DEFAULT_PROFILE_ID,
                created_at: record.created_at.clone(),
                is_open: details.is_open,
                last_used_at: details.last_used_at,
                mail_accounts: details.mail_accounts,
                calendar_accounts: details.calendar_accounts,
            }
        })
        .collect();
    Ok(ProfilesSnapshot {
        active_profile_id: active.id.clone(),
        active_profile_name: active.name.clone(),
        active_data_dir: active.data_dir.to_string_lossy().into_owned(),
        is_custom_dir: active.is_custom_dir,
        default_profile_id: registry.default_profile_id,
        profiles,
    })
}

/// Registers a new profile (with standard or user-chosen path) and initializes
/// its directory on disk.
pub fn create_profile(
    active: &ActiveProfile,
    name: &str,
    custom_path: Option<&str>,
) -> Result<(ProfileSummary, ProfilesSnapshot), String> {
    let validated_name = validate_profile_name(name)?;
    let mut registry = load_registry(&active.base_data_dir)?;
    if registry
        .profiles
        .iter()
        .any(|profile| profile.name.eq_ignore_ascii_case(&validated_name))
    {
        return Err(format!(
            "A profile named \"{validated_name}\" already exists."
        ));
    }
    let taken: HashSet<String> = registry
        .profiles
        .iter()
        .map(|profile| profile.id.clone())
        .collect();
    let id = slugify_profile_name(&validated_name, &taken);
    // Verify the generated id is valid for keychain scoping.
    let _ = KeychainScope::profile(&id)?;

    let normalized_custom = match custom_path.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => {
            let validated =
                validate_custom_dir(&active.base_data_dir, Path::new(raw), &registry.profiles)?;
            Some(validated.to_string_lossy().into_owned())
        }
        None => None,
    };

    let record = ProfileRecord {
        id: id.clone(),
        name: validated_name,
        path: normalized_custom,
        created_at: Utc::now().to_rfc3339(),
    };
    let target_dir = profile_data_dir(&active.base_data_dir, &record);
    fs::create_dir_all(&target_dir)
        .map_err(|error| format!("Could not create profile folder: {error}"))?;
    crate::restrict_data_dir_to_owner(&target_dir);

    registry.profiles.push(record.clone());
    save_registry(&active.base_data_dir, &registry)?;

    let next_snapshot = snapshot(active)?;
    let summary = next_snapshot
        .profiles
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or_else(|| "Created profile missing from snapshot".to_string())?;
    Ok((summary, next_snapshot))
}

pub fn rename_profile(
    active: &ActiveProfile,
    id: &str,
    new_name: &str,
) -> Result<ProfilesSnapshot, String> {
    let validated_name = validate_profile_name(new_name)?;
    let mut registry = load_registry(&active.base_data_dir)?;
    if registry
        .profiles
        .iter()
        .any(|profile| profile.id != id && profile.name.eq_ignore_ascii_case(&validated_name))
    {
        return Err(format!(
            "A profile named \"{validated_name}\" already exists."
        ));
    }
    let record = registry
        .profiles
        .iter_mut()
        .find(|profile| profile.id == id)
        .ok_or_else(|| "Profile not found.".to_string())?;
    record.name = validated_name;
    save_registry(&active.base_data_dir, &registry)?;
    snapshot(active)
}

pub fn set_default_profile(active: &ActiveProfile, id: &str) -> Result<ProfilesSnapshot, String> {
    let mut registry = load_registry(&active.base_data_dir)?;
    if !registry.profiles.iter().any(|profile| profile.id == id) {
        return Err("Profile not found.".to_string());
    }
    registry.default_profile_id = id.to_string();
    save_registry(&active.base_data_dir, &registry)?;
    snapshot(active)
}

/// Deletes an inactive profile from `profiles.json`, cleans up its scoped OS
/// keychain secrets, and optionally removes its folder from disk. Keychain
/// cleanup runs first and aborts the deletion on error so the profile entry
/// and database remain available to retry.
pub fn delete_profile(
    active: &ActiveProfile,
    id: &str,
    delete_files: bool,
) -> Result<ProfilesSnapshot, String> {
    if id == DEFAULT_PROFILE_ID {
        return Err("The Default profile cannot be deleted.".into());
    }
    if !active.is_custom_dir && active.id == id {
        return Err("Close or switch away from this profile before deleting it.".into());
    }

    let mut registry = load_registry(&active.base_data_dir)?;
    let Some(position) = registry
        .profiles
        .iter()
        .position(|profile| profile.id == id)
    else {
        return Err("Profile not found.".into());
    };
    let target_dir = profile_data_dir(&active.base_data_dir, &registry.profiles[position]);
    if is_profile_locked(&target_dir) {
        return Err("Close this profile in its other window before deleting it.".into());
    }

    let scope = KeychainScope::profile(id)?;
    clear_profile_keychain_entries(&scope, &target_dir)?;

    registry.profiles.remove(position);
    if registry.default_profile_id == id {
        registry.default_profile_id = DEFAULT_PROFILE_ID.to_string();
    }
    save_registry(&active.base_data_dir, &registry)?;

    if delete_files
        && target_dir.exists()
        && normalize_path(&target_dir) != normalize_path(&active.base_data_dir)
    {
        fs::remove_dir_all(&target_dir).map_err(|error| {
            format!("Profile removed, but could not delete its folder: {error}")
        })?;
    }

    snapshot(active)
}

fn clear_profile_keychain_entries(scope: &KeychainScope, target_dir: &Path) -> Result<(), String> {
    let mut fixed = vec![
        (KeychainDomain::SendingDevice, "installation".to_string()),
        (KeychainDomain::Mail, crate::auth::LEGACY_KEY.to_string()),
        (KeychainDomain::Mail, "ai-provider-api-key".to_string()),
        (
            KeychainDomain::ReplicatedSync,
            "device-signing-key".to_string(),
        ),
        (
            KeychainDomain::ReplicatedSync,
            "device-x25519-key".to_string(),
        ),
        (
            KeychainDomain::ReplicatedSync,
            "device-mlkem-seed".to_string(),
        ),
        (
            KeychainDomain::ReplicatedSync,
            "device-mldsa-seed".to_string(),
        ),
    ];
    for provider in [
        "openai",
        "anthropic",
        "openrouter",
        "fireworks",
        "straitly",
        "custom",
    ] {
        fixed.push((
            KeychainDomain::Mail,
            format!("ai-provider-api-key:{provider}"),
        ));
    }
    let db_entries = collect_profile_keychain_entries(&target_dir.join(DB_FILENAME))?;
    for (domain, account) in fixed.into_iter().chain(db_entries) {
        keychain::delete_for_scope(scope, domain, &account)?;
    }
    Ok(())
}

/// Resolves the CLI arguments needed to launch `id`.
pub fn launch_args_for_profile(active: &ActiveProfile, id: &str) -> Result<Vec<String>, String> {
    let registry = load_registry(&active.base_data_dir)?;
    if !registry.profiles.iter().any(|profile| profile.id == id) {
        return Err("Profile not found.".into());
    }
    Ok(vec!["--profile".to_string(), id.to_string()])
}

/// Opens a new ThreeStrands instance running the specified CLI arguments.
#[allow(dead_code)]
pub async fn spawn_profile_instance(args: Vec<String>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if macos::is_app_bundle() {
            return macos::open_new_instance_with_args(&args).await;
        }
    }
    let exe = std::env::current_exe()
        .map_err(|error| format!("Could not find the ThreeStrands executable: {error}"))?;
    std::process::Command::new(exe)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not launch ThreeStrands: {error}"))?;
    Ok(())
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::Mutex;

    use block2::RcBlock;
    use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
    use objc2_foundation::{NSArray, NSBundle, NSError, NSString};

    pub(super) fn is_app_bundle() -> bool {
        NSBundle::mainBundle()
            .bundleURL()
            .path()
            .is_some_and(|path| path.to_string().ends_with(".app"))
    }

    pub(super) async fn open_new_instance_with_args(args: &[String]) -> Result<(), String> {
        let (sender, receiver) = tokio::sync::oneshot::channel::<Result<(), String>>();
        {
            let bundle = NSBundle::mainBundle().bundleURL();
            if !bundle
                .path()
                .is_some_and(|path| path.to_string().ends_with(".app"))
            {
                return Err("not running from an app bundle".into());
            }
            let configuration = NSWorkspaceOpenConfiguration::configuration();
            configuration.setCreatesNewApplicationInstance(true);
            configuration.setActivates(true);
            let ns_strings: Vec<_> = args.iter().map(|arg| NSString::from_str(arg)).collect();
            let ns_args = NSArray::from_retained_slice(&ns_strings);
            configuration.setArguments(&ns_args);

            let sender = Mutex::new(Some(sender));
            let completion =
                RcBlock::new(move |_: *mut NSRunningApplication, error: *mut NSError| {
                    // SAFETY: AppKit passes either null or a valid NSError for the duration of the callback.
                    let result = match unsafe { error.as_ref() } {
                        None => Ok(()),
                        Some(error) => Err(error.localizedDescription().to_string()),
                    };
                    if let Some(sender) = sender.lock().ok().and_then(|mut sender| sender.take()) {
                        let _ = sender.send(result);
                    }
                });
            NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
                &bundle,
                &configuration,
                Some(&completion),
            );
        }
        receiver
            .await
            .map_err(|_| "macOS did not finish launching the profile".to_string())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        std::iter::once("threestrands")
            .chain(items.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn parses_profile_and_profile_dir_flags() {
        assert_eq!(parse_cli_selection(&argv(&[])).unwrap(), None);
        assert_eq!(
            parse_cli_selection(&argv(&["--profile", "demo"])).unwrap(),
            Some(CliProfileSelection::Named("demo".into()))
        );
        assert_eq!(
            parse_cli_selection(&argv(&["--profile=Work Profile"])).unwrap(),
            Some(CliProfileSelection::Named("Work Profile".into()))
        );
        assert_eq!(
            parse_cli_selection(&argv(&["--profile-dir", "/tmp/demo"])).unwrap(),
            Some(CliProfileSelection::Dir(PathBuf::from("/tmp/demo")))
        );
        assert_eq!(
            parse_cli_selection(&argv(&["--profile-dir=/tmp/demo"])).unwrap(),
            Some(CliProfileSelection::Dir(PathBuf::from("/tmp/demo")))
        );
        assert!(parse_cli_selection(&argv(&["--profile"])).is_err());
        assert!(parse_cli_selection(&argv(&["--profile="])).is_err());
        assert!(
            parse_cli_selection(&argv(&["--profile", "a", "--profile-dir", "/tmp/b"])).is_err()
        );
    }

    #[test]
    fn strip_profile_args_leaves_only_launch_targets() {
        let input = argv(&[
            "--profile",
            "demo",
            "--profile-dir=/tmp/other.ics",
            "mailto:hi@example.com",
            "invite.ics",
        ]);
        assert_eq!(
            strip_profile_args(&input),
            argv(&["mailto:hi@example.com", "invite.ics"])
        );
    }

    #[test]
    fn slugify_produces_valid_unique_non_default_keychain_ids() {
        let mut taken = HashSet::from([DEFAULT_PROFILE_ID.to_string()]);
        let s1 = slugify_profile_name("Demo Video 1!", &taken);
        assert_eq!(s1, "demo-video-1");
        assert!(KeychainScope::profile(&s1).is_ok());
        taken.insert(s1);

        let s2 = slugify_profile_name("Demo Video 1!", &taken);
        assert_eq!(s2, "demo-video-1-2");
        assert!(KeychainScope::profile(&s2).is_ok());

        let s3 = slugify_profile_name("default", &taken);
        assert_ne!(s3, DEFAULT_PROFILE_ID);
        assert!(KeychainScope::profile(&s3).is_ok());

        let s4 = slugify_profile_name("!!!", &taken);
        assert_eq!(s4, "profile");
        assert!(KeychainScope::profile(&s4).is_ok());
    }

    #[test]
    fn startup_resolution_auto_registers_named_profiles_and_isolates_storage() {
        let temp = crate::test_util::TempDir::named("profiles-resolve");
        let base = temp.path();

        let default = resolve_selection(base, None).unwrap();
        assert_eq!(default.id, "default");
        assert!(default.is_default_storage);
        assert_eq!(default.data_dir, base);
        assert_eq!(default.window_title(), "ThreeStrands");
        assert_eq!(default.window_state_filename(), "window-state.json");
        assert_eq!(default.log_file_name(), None);

        let demo =
            resolve_selection(base, Some(CliProfileSelection::Named("Demo Video".into()))).unwrap();
        assert_eq!(demo.id, "demo-video");
        assert_eq!(demo.name, "Demo Video");
        assert!(!demo.is_default_storage);
        assert_eq!(demo.data_dir, base.join("profiles").join("demo-video"));
        assert_eq!(demo.window_title(), "ThreeStrands — Demo Video");
        assert_eq!(demo.window_state_filename(), "window-state-demo-video.json");
        assert_eq!(
            demo.log_file_name().as_deref(),
            Some("ThreeStrands-demo-video")
        );

        // Resolving again by display name (case-insensitive) reuses the same profile.
        let demo_again =
            resolve_selection(base, Some(CliProfileSelection::Named("demo video".into()))).unwrap();
        assert_eq!(demo_again.id, demo.id);
        assert_eq!(demo_again.data_dir, demo.data_dir);
    }

    #[test]
    fn custom_profile_dir_derives_stable_scope_and_is_marked_custom() {
        let temp = crate::test_util::TempDir::named("profiles-custom-dir");
        let base = temp.path().join("base");
        let custom = temp.path().join("demo-capture");

        let p1 = resolve_selection(&base, Some(CliProfileSelection::Dir(custom.clone()))).unwrap();
        let p2 = resolve_selection(&base, Some(CliProfileSelection::Dir(custom.clone()))).unwrap();
        assert!(p1.is_custom_dir);
        assert!(!p1.is_default_storage);
        assert_eq!(p1.id, p2.id);
        assert!(p1.id.starts_with("dir-"));
        assert_eq!(p1.data_dir, custom);
        assert_eq!(p1.name, "demo-capture");
        assert_eq!(
            p1.launch_args(),
            vec!["--profile-dir", custom.to_string_lossy().as_ref()]
        );
    }

    #[test]
    fn profile_lock_blocks_concurrent_open_and_detects_locked_state() {
        let temp = crate::test_util::TempDir::named("profiles-lock");
        let dir = temp.path().join("p1");
        assert!(!is_profile_locked(&dir));
        let lock = ProfileLock::acquire(&dir).unwrap();
        assert!(is_profile_locked(&dir));
        assert!(ProfileLock::acquire(&dir).is_err());
        drop(lock);
        assert!(!is_profile_locked(&dir));
    }

    #[test]
    fn create_rename_default_and_delete_lifecycle() {
        let temp = crate::test_util::TempDir::named("profiles-crud");
        let base = temp.path().join("base");
        let custom = temp.path().join("custom-folder");
        let active = resolve_selection(&base, None).unwrap();

        let (created, snap) = create_profile(&active, "Video Demo", None).unwrap();
        assert_eq!(created.id, "video-demo");
        assert_eq!(snap.profiles.len(), 2);

        let (custom_created, _) =
            create_profile(&active, "Custom Demo", Some(custom.to_str().unwrap())).unwrap();
        assert_eq!(custom_created.path, custom.to_string_lossy());
        assert!(custom.is_dir());

        // Overlapping custom folders are refused.
        assert!(create_profile(
            &active,
            "Nested",
            Some(custom.join("sub").to_str().unwrap())
        )
        .is_err());
        assert!(create_profile(&active, "Base Overlap", Some(base.to_str().unwrap())).is_err());

        // Rename & set default
        let snap = rename_profile(&active, "video-demo", "Clean Demo").unwrap();
        assert_eq!(
            snap.profiles
                .iter()
                .find(|p| p.id == "video-demo")
                .unwrap()
                .name,
            "Clean Demo"
        );
        let snap = set_default_profile(&active, "video-demo").unwrap();
        assert_eq!(snap.default_profile_id, "video-demo");

        // Cannot delete default or active profile.
        assert!(delete_profile(&active, "default", false).is_err());

        // Locked profile cannot be deleted.
        let lock = ProfileLock::acquire(&custom).unwrap();
        assert!(delete_profile(&active, &custom_created.id, true).is_err());
        drop(lock);

        // Deleting default-marked profile resets default_profile_id back to "default" and removes files when requested.
        let snap = delete_profile(&active, "video-demo", true).unwrap();
        assert_eq!(snap.default_profile_id, "default");
        assert!(!base.join("profiles").join("video-demo").exists());

        // Deleting without delete_files keeps the folder on disk.
        let _ = delete_profile(&active, &custom_created.id, false).unwrap();
        assert!(custom.exists());
    }

    #[test]
    fn delete_profile_keeps_registry_and_files_when_keychain_enumeration_fails() {
        let temp = crate::test_util::TempDir::named("profiles-delete-keychain-fail");
        let base = temp.path().join("base");
        let active = resolve_selection(&base, None).unwrap();
        let (created, _) = create_profile(&active, "Secret Cleanup", None).unwrap();
        let profile_dir = PathBuf::from(&created.path);
        let db_path = profile_dir.join(DB_FILENAME);

        let assert_still_registered = || {
            assert!(db_path.exists());
            assert!(profile_dir.exists());
            assert!(load_registry(&active.base_data_dir)
                .unwrap()
                .profiles
                .iter()
                .any(|profile| profile.id == created.id));
        };

        fs::write(
            &db_path,
            b"not a sqlite database, just garbage bytes that are not a valid header at all",
        )
        .unwrap();
        assert!(delete_profile(&active, &created.id, true).is_err());
        assert_still_registered();

        fs::remove_file(&db_path).unwrap();
        let connection = rusqlite::Connection::open(&db_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE accounts (email, oauth_client_id);
                 INSERT INTO accounts VALUES (X'00ff', NULL);",
            )
            .unwrap();
        drop(connection);
        assert!(delete_profile(&active, &created.id, true).is_err());
        assert_still_registered();

        // Once the database no longer blocks enumeration, deletion succeeds.
        fs::remove_file(&db_path).unwrap();
        let snap = delete_profile(&active, &created.id, true).unwrap();
        assert!(!snap.profiles.iter().any(|p| p.id == created.id));
        assert!(!profile_dir.exists());
    }

    fn write_test_db(dir: &Path, mail: &[(&str, i64)], calendar: &[&str]) {
        fs::create_dir_all(dir).unwrap();
        let connection = rusqlite::Connection::open(dir.join("threestrands.sqlite")).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE accounts (email TEXT PRIMARY KEY, sort_order INTEGER NOT NULL); \
                 CREATE TABLE calendar_accounts (email TEXT PRIMARY KEY);",
            )
            .unwrap();
        for (email, sort_order) in mail {
            connection
                .execute(
                    "INSERT INTO accounts (email, sort_order) VALUES (?1, ?2)",
                    rusqlite::params![email, sort_order],
                )
                .unwrap();
        }
        for email in calendar {
            connection
                .execute(
                    "INSERT INTO calendar_accounts (email) VALUES (?1)",
                    rusqlite::params![email],
                )
                .unwrap();
        }
    }

    #[test]
    fn inspect_reads_accounts_from_a_real_sqlite() {
        let temp = crate::test_util::TempDir::named("inspect-sqlite");
        let dir = temp.path().join("profile");
        write_test_db(
            &dir,
            &[("b@example.com", 0), ("a@example.com", 1)],
            &["y@example.com", "x@example.com"],
        );

        let details = inspect_profile(&dir, false);
        // Mail order follows sort_order, not the alphabet; calendar is
        // ordered by address.
        assert_eq!(
            details.mail_accounts,
            ["b@example.com".to_string(), "a@example.com".to_string()]
        );
        assert_eq!(
            details.calendar_accounts,
            ["x@example.com".to_string(), "y@example.com".to_string()]
        );
        assert!(!details.is_open);
        assert!(details.last_used_at.is_some());
    }

    #[test]
    fn inspect_tolerates_a_missing_database_without_creating_anything() {
        let temp = crate::test_util::TempDir::named("inspect-missing");
        let dir = temp.path().join("no-such-profile");

        let details = inspect_profile(&dir, false);
        assert!(details.mail_accounts.is_empty());
        assert!(details.calendar_accounts.is_empty());
        assert!(!details.is_open);
        assert_eq!(details.last_used_at, None);
        assert!(!dir.exists(), "inspect must not create the folder");
    }

    #[test]
    fn inspect_tolerates_a_garbage_database_file() {
        let temp = crate::test_util::TempDir::named("inspect-garbage");
        let dir = temp.path().join("profile");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("threestrands.sqlite"),
            b"this is not a sqlite database",
        )
        .unwrap();

        let details = inspect_profile(&dir, false);
        assert!(details.mail_accounts.is_empty());
        assert!(details.calendar_accounts.is_empty());
        assert!(details.last_used_at.is_some(), "the file exists");
    }

    #[test]
    fn inspect_tolerates_a_database_without_the_account_tables() {
        let temp = crate::test_util::TempDir::named("inspect-no-tables");
        let dir = temp.path().join("profile");
        fs::create_dir_all(&dir).unwrap();
        let connection = rusqlite::Connection::open(dir.join("threestrands.sqlite")).unwrap();
        connection
            .execute_batch("CREATE TABLE something_else (id INTEGER);")
            .unwrap();
        drop(connection);

        let details = inspect_profile(&dir, false);
        assert!(details.mail_accounts.is_empty());
        assert!(details.calendar_accounts.is_empty());
    }

    #[test]
    fn inspect_marks_active_and_locked_profiles_open() {
        let temp = crate::test_util::TempDir::named("inspect-open");
        let dir = temp.path().join("profile");

        assert!(inspect_profile(&dir, true).is_open);

        let lock = ProfileLock::acquire(&dir).unwrap();
        let held = inspect_profile(&dir, false);
        assert!(held.is_open, "another holder has the profile lock");
        assert!(
            held.last_used_at.is_some(),
            "the stamped lock file counts as used"
        );
        drop(lock);
        assert!(!inspect_profile(&dir, false).is_open);
    }

    #[test]
    fn lock_acquire_stamps_the_lock_file() {
        let temp = crate::test_util::TempDir::named("lock-stamp");
        let dir = temp.path().join("profile");
        fs::create_dir_all(&dir).unwrap();
        let lock_path = dir.join(LOCK_FILENAME);
        fs::write(&lock_path, "stale contents to replace\n").unwrap();
        let stale_time = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        OpenOptions::new()
            .write(true)
            .open(&lock_path)
            .unwrap()
            .set_modified(stale_time)
            .unwrap();
        let stale_modified = fs::metadata(&lock_path).unwrap().modified().unwrap();

        let _lock = ProfileLock::acquire(&dir).unwrap();

        let contents = fs::read_to_string(&lock_path).unwrap();
        assert_eq!(contents, format!("{}\ndesktop\n", std::process::id()));
        let modified = fs::metadata(&lock_path).unwrap().modified().unwrap();
        assert!(
            modified > stale_modified,
            "the stamp refreshes the lock mtime"
        );
    }

    #[test]
    fn snapshot_includes_profile_details() {
        let temp = crate::test_util::TempDir::named("snapshot-details");
        let base = temp.path().join("base");
        let active = resolve_selection(&base, None).unwrap();
        write_test_db(&base, &[("a@example.com", 0)], &["c@example.com"]);

        let snap = snapshot(&active).unwrap();
        let default = &snap.profiles[0];
        assert!(default.is_open, "the active profile is open");
        assert!(default.last_used_at.is_some());
        assert_eq!(default.mail_accounts, ["a@example.com".to_string()]);
        assert_eq!(default.calendar_accounts, ["c@example.com".to_string()]);

        let value = serde_json::to_value(default).unwrap();
        assert_eq!(value["isOpen"], true);
        assert_eq!(value["mailAccounts"], serde_json::json!(["a@example.com"]));
        assert_eq!(
            value["calendarAccounts"],
            serde_json::json!(["c@example.com"])
        );
        assert!(value["lastUsedAt"].is_string());

        // A profile with no database yet reports no accounts, closed,
        // and never used.
        let (_, snap) = create_profile(&active, "Work", None).unwrap();
        let work = snap.profiles.iter().find(|p| p.id == "work").unwrap();
        assert!(!work.is_open);
        assert_eq!(work.last_used_at, None);
        assert!(work.mail_accounts.is_empty());
        assert!(work.calendar_accounts.is_empty());
    }

    #[test]
    fn lock_conflict_names_a_daemon_holder() {
        let temp = crate::test_util::TempDir::named("lock-daemon");
        let dir = temp.path().join("profile");
        let _lock = ProfileLock::acquire_for_mode(&dir, "daemon").unwrap();
        let contents = fs::read_to_string(dir.join(LOCK_FILENAME)).unwrap();
        assert_eq!(contents, format!("{}\ndaemon\n", std::process::id()));
        let error = ProfileLock::acquire(&dir).unwrap_err();
        assert_eq!(
            error,
            "This profile is already open in a running ThreeStrands daemon."
        );
    }

    #[test]
    fn lock_conflict_names_a_desktop_holder() {
        let temp = crate::test_util::TempDir::named("lock-desktop");
        let dir = temp.path().join("profile");
        let _lock = ProfileLock::acquire(&dir).unwrap();
        let error = ProfileLock::acquire_for_mode(&dir, "daemon").unwrap_err();
        assert_eq!(
            error,
            "This profile is already open in another ThreeStrands window."
        );
    }
}
