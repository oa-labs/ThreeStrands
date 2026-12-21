//! OS TXT-record resolution for mail verification (DKIM keys, DMARC records).
//!
//! Self-contained on purpose: this module uses only `std`, `libc` (unix),
//! `windows` (Windows), `tokio`, `async-trait`, and `thiserror`, and never
//! imports anything else from the app crate. Stage 2b (the DKIM verifier) is
//! the first consumer; nothing calls this yet.
//!
//! Privacy: a queried name reveals which sender's mail is being checked, so
//! nothing here logs names or answers, and [`DnsError`] messages never embed
//! the queried name.

#![expect(
    dead_code,
    reason = "first caller lands in Mail Verification Stage 2b (threestrands-u2z.4)"
)]

use std::collections::HashMap;
#[cfg(test)]
use std::collections::VecDeque;
use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

pub(crate) mod wire;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod unsupported;
#[cfg(target_os = "windows")]
mod windows;

pub use unsupported::UnsupportedResolver;

/// How long a single OS resolver call may run before it reports
/// [`DnsError::Timeout`]. The blocking work itself runs on Tokio's blocking
/// pool (see [`run_blocking_with_timeout`]); the timer only bounds how long
/// the caller waits.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// Shortest TTL the cache will honor for a `Found` answer.
pub const MIN_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
/// Longest TTL the cache will honor for a `Found` answer.
pub const MAX_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Fixed cache lifetime for `NoRecords` answers, whatever DNS reported.
pub const NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
/// Default bound on [`CachingResolver`] entries.
pub const DEFAULT_MAX_CACHE_ENTRIES: usize = 1024;

/// Why a [`DnsName`] was rejected. Carries no part of the input: error text
/// that echoes untrusted names must never reach logs or UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DnsNameError {
    #[error("DNS name is empty")]
    Empty,
    #[error("DNS name is too long")]
    TooLong,
    #[error("DNS name has an empty label")]
    EmptyLabel,
    #[error("DNS name has a label that is too long")]
    LabelTooLong,
    #[error("DNS name contains an invalid character")]
    InvalidCharacter,
    #[error("DNS name has a label starting or ending with a hyphen")]
    InvalidLabel,
}

/// A validated, ASCII-lowercased DNS query name.
///
/// Construction rejects empty names, names over 253 bytes, empty or
/// over-63-byte labels, and any byte outside LDH (letters, digits, hyphen)
/// plus `_` and `.` separators (DKIM selectors and `_dmarc`/`_domainkey`
/// labels need the underscore). A single trailing dot (FQDN form) is
/// stripped. No IDNA conversion happens here; callers pass A-labels.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DnsName {
    name: String,
}

impl DnsName {
    pub const MAX_LEN: usize = 253;
    pub const MAX_LABEL_LEN: usize = 63;

    pub fn parse(input: &str) -> Result<Self, DnsNameError> {
        let stripped = input.strip_suffix('.').unwrap_or(input);
        if stripped.is_empty() {
            return Err(DnsNameError::Empty);
        }
        if stripped.len() > Self::MAX_LEN {
            return Err(DnsNameError::TooLong);
        }
        for label in stripped.split('.') {
            if label.is_empty() {
                return Err(DnsNameError::EmptyLabel);
            }
            if label.len() > Self::MAX_LABEL_LEN {
                return Err(DnsNameError::LabelTooLong);
            }
            if label.starts_with('-') || label.ends_with('-') {
                return Err(DnsNameError::InvalidLabel);
            }
            for byte in label.bytes() {
                let allowed = byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
                if !allowed {
                    return Err(DnsNameError::InvalidCharacter);
                }
            }
        }
        Ok(Self {
            name: stripped.to_ascii_lowercase(),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.name
    }

    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.name.split('.')
    }

    /// Prepend one label, e.g. `_dmarc` in front of a domain. The result is
    /// re-validated as a whole.
    pub fn prepend_label(&self, label: &str) -> Result<Self, DnsNameError> {
        Self::parse(&format!("{label}.{}", self.name))
    }
}

impl fmt::Display for DnsName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

impl FromStr for DnsName {
    type Err = DnsNameError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<&str> for DnsName {
    type Error = DnsNameError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl TryFrom<String> for DnsName {
    type Error = DnsNameError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

/// One TXT record. Character-strings stay separate byte strings because
/// DKIM concatenates them; the wire format has no text encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxtRecord {
    pub strings: Vec<Vec<u8>>,
}

impl TxtRecord {
    pub fn concatenated(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for string in &self.strings {
            out.extend_from_slice(string);
        }
        out
    }
}

/// The outcome of a TXT lookup.
///
/// `NoRecords` is an authoritative "nothing there" (NXDOMAIN or NODATA),
/// distinct from a lookup failure ([`DnsError`]): the caller may treat it as
/// a definite absence, and the cache may store it (briefly).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TxtAnswer {
    Found {
        records: Vec<TxtRecord>,
        ttl: Duration,
    },
    NoRecords {
        ttl: Duration,
    },
}

impl TxtAnswer {
    pub fn ttl(&self) -> Duration {
        match self {
            TxtAnswer::Found { ttl, .. } | TxtAnswer::NoRecords { ttl } => *ttl,
        }
    }
}

/// A failed TXT lookup. Variant messages are fixed text: they never embed
/// the queried name or any answer data. Temporary failures ([`Timeout`],
/// [`Unavailable`]) must not be cached by callers.
///
/// [`Timeout`]: DnsError::Timeout
/// [`Unavailable`]: DnsError::Unavailable
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DnsError {
    #[error("DNS lookup timed out")]
    Timeout,
    #[error("DNS lookup unavailable")]
    Unavailable,
    #[error("DNS response was malformed")]
    Malformed,
    #[error("DNS TXT lookup is not supported on this platform")]
    Unsupported,
}

/// Time source for [`CachingResolver`], so tests can control expiry.
pub trait DnsClock: Send + Sync {
    fn now(&self) -> SystemTime;
}

/// The real system clock.
pub struct SystemDnsClock;

impl DnsClock for SystemDnsClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// A clock tests set and advance by hand.
pub struct ManualClock {
    current: Mutex<SystemTime>,
}

impl ManualClock {
    pub fn new(start: SystemTime) -> Self {
        Self {
            current: Mutex::new(start),
        }
    }

    pub fn set(&self, time: SystemTime) {
        *self.lock() = time;
    }

    pub fn advance(&self, by: Duration) {
        let mut current = self.lock();
        *current = current.checked_add(by).unwrap_or(*current);
    }

    fn lock(&self) -> MutexGuard<'_, SystemTime> {
        match self.current.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

impl DnsClock for ManualClock {
    fn now(&self) -> SystemTime {
        *self.lock()
    }
}

/// Resolves TXT records through the operating system's resolver.
///
/// Implementations must not log the queried name above debug level, and
/// errors must not embed it.
#[async_trait::async_trait]
pub trait TxtResolver: Send + Sync {
    async fn lookup_txt(&self, name: &DnsName) -> Result<TxtAnswer, DnsError>;
}

/// A shared resolver, such as the one [`system_resolver`] returns.
pub type SharedTxtResolver = Arc<dyn TxtResolver>;

/// Run blocking resolver work on Tokio's blocking pool with an overall
/// timeout. On timeout the blocking call itself keeps running in the
/// background until the OS answers or gives up; only the wait is bounded.
pub(crate) async fn run_blocking_with_timeout<F>(work: F) -> Result<TxtAnswer, DnsError>
where
    F: FnOnce() -> Result<TxtAnswer, DnsError> + Send + 'static,
{
    match tokio::time::timeout(LOOKUP_TIMEOUT, tokio::task::spawn_blocking(work)).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(DnsError::Unavailable),
        Err(_) => Err(DnsError::Timeout),
    }
}

/// How long an answer may be cached: `Found` TTLs clamp to
/// [`MIN_CACHE_TTL`]..=[`MAX_CACHE_TTL`]; `NoRecords` always gets the fixed
/// [`NEGATIVE_CACHE_TTL`] so a missing record is rechecked fairly soon.
fn clamped_cache_ttl(answer: &TxtAnswer) -> Duration {
    match answer {
        TxtAnswer::Found { ttl, .. } => (*ttl).max(MIN_CACHE_TTL).min(MAX_CACHE_TTL),
        TxtAnswer::NoRecords { .. } => NEGATIVE_CACHE_TTL,
    }
}

struct CacheEntry {
    answer: TxtAnswer,
    expires_at: SystemTime,
}

/// In-memory TTL cache in front of another [`TxtResolver`].
///
/// Honors each answer's TTL clamped to [`MIN_CACHE_TTL`]..=[`MAX_CACHE_TTL`]
/// (`NoRecords` uses the fixed [`NEGATIVE_CACHE_TTL`]), holds at most a
/// bounded number of entries (the soonest to expire is evicted first), and
/// never caches errors. This cache is session-local by design; persistent
/// verdict storage belongs to the DKIM layer above it.
pub struct CachingResolver<R: TxtResolver> {
    inner: R,
    clock: Arc<dyn DnsClock>,
    max_entries: usize,
    entries: Mutex<HashMap<DnsName, CacheEntry>>,
}

impl<R: TxtResolver> CachingResolver<R> {
    pub fn new(inner: R) -> Self {
        Self::with_clock_and_max_entries(inner, Arc::new(SystemDnsClock), DEFAULT_MAX_CACHE_ENTRIES)
    }

    pub fn with_clock(inner: R, clock: Arc<dyn DnsClock>) -> Self {
        Self::with_clock_and_max_entries(inner, clock, DEFAULT_MAX_CACHE_ENTRIES)
    }

    pub fn with_max_entries(inner: R, max_entries: usize) -> Self {
        Self::with_clock_and_max_entries(inner, Arc::new(SystemDnsClock), max_entries)
    }

    /// A `max_entries` of 0 still caches the single most recent entry.
    pub fn with_clock_and_max_entries(
        inner: R,
        clock: Arc<dyn DnsClock>,
        max_entries: usize,
    ) -> Self {
        Self {
            inner,
            clock,
            max_entries: max_entries.max(1),
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn cached_len(&self) -> usize {
        self.lock_entries().len()
    }

    fn lock_entries(&self) -> MutexGuard<'_, HashMap<DnsName, CacheEntry>> {
        match self.entries.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn store(&self, name: DnsName, answer: TxtAnswer) {
        let now = self.clock.now();
        let ttl = clamped_cache_ttl(&answer);
        let expires_at = now.checked_add(ttl).unwrap_or(now);
        let mut entries = self.lock_entries();
        entries.retain(|_, entry| entry.expires_at > now);
        if !entries.contains_key(&name) && entries.len() >= self.max_entries {
            let evict = entries
                .iter()
                .min_by_key(|(_, entry)| entry.expires_at)
                .map(|(key, _)| key.clone());
            if let Some(key) = evict {
                entries.remove(&key);
            }
        }
        entries.insert(name, CacheEntry { answer, expires_at });
    }
}

#[async_trait::async_trait]
impl<R: TxtResolver> TxtResolver for CachingResolver<R> {
    async fn lookup_txt(&self, name: &DnsName) -> Result<TxtAnswer, DnsError> {
        let now = self.clock.now();
        {
            let entries = self.lock_entries();
            if let Some(entry) = entries.get(name) {
                if entry.expires_at > now {
                    return Ok(entry.answer.clone());
                }
            }
        }
        let answer = self.inner.lookup_txt(name).await?;
        self.store(name.clone(), answer.clone());
        Ok(answer)
    }
}

/// Scriptable resolver for tests: answers queued per name are returned in
/// order (the last one repeats), and every lookup is counted so tests can
/// assert that no DNS traffic happened (e.g. DKIM body-hash failures).
#[cfg(test)]
#[derive(Clone, Default)]
pub struct MockResolver {
    state: Arc<Mutex<MockState>>,
}

#[cfg(test)]
#[derive(Default)]
struct MockState {
    scripts: HashMap<DnsName, VecDeque<Result<TxtAnswer, DnsError>>>,
    calls: usize,
    calls_by_name: HashMap<DnsName, usize>,
}

#[cfg(test)]
impl MockResolver {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue one more scripted result for `name`.
    pub fn script(&self, name: &DnsName, result: Result<TxtAnswer, DnsError>) -> &Self {
        self.lock()
            .scripts
            .entry(name.clone())
            .or_default()
            .push_back(result);
        self
    }

    pub fn answer(&self, name: &DnsName, answer: TxtAnswer) -> &Self {
        self.script(name, Ok(answer))
    }

    pub fn error(&self, name: &DnsName, error: DnsError) -> &Self {
        self.script(name, Err(error))
    }

    pub fn call_count(&self) -> usize {
        self.lock().calls
    }

    pub fn calls_for(&self, name: &DnsName) -> usize {
        self.lock().calls_by_name.get(name).copied().unwrap_or(0)
    }

    fn lock(&self) -> MutexGuard<'_, MockState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

#[cfg(test)]
#[async_trait::async_trait]
impl TxtResolver for MockResolver {
    async fn lookup_txt(&self, name: &DnsName) -> Result<TxtAnswer, DnsError> {
        let mut state = self.lock();
        state.calls += 1;
        *state.calls_by_name.entry(name.clone()).or_insert(0) += 1;
        let Some(queue) = state.scripts.get_mut(name) else {
            return Err(DnsError::Unavailable);
        };
        if queue.len() > 1 {
            queue.pop_front().unwrap_or(Err(DnsError::Unavailable))
        } else {
            queue.front().cloned().unwrap_or(Err(DnsError::Unavailable))
        }
    }
}

/// The operating system's TXT resolver for this platform: macOS
/// (`DNSServiceQueryRecord`), Windows (`DnsQuery_W`), or Linux
/// (`res_query`). Every other target, Android included, gets
/// [`UnsupportedResolver`].
#[allow(unreachable_code)]
pub fn system_resolver() -> SharedTxtResolver {
    #[cfg(target_os = "macos")]
    return Arc::new(macos::MacOsResolver);
    #[cfg(target_os = "windows")]
    return Arc::new(windows::WindowsResolver);
    #[cfg(target_os = "linux")]
    return Arc::new(linux::LinuxResolver);
    Arc::new(UnsupportedResolver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn name(s: &str) -> DnsName {
        DnsName::parse(s).expect("valid test name")
    }

    fn found(ttl_secs: u64) -> TxtAnswer {
        TxtAnswer::Found {
            records: vec![TxtRecord {
                strings: vec![b"v=DKIM1; k=rsa; p=KEY".to_vec()],
            }],
            ttl: Duration::from_secs(ttl_secs),
        }
    }

    fn caching(
        mock: MockResolver,
        clock: &Arc<ManualClock>,
        max_entries: usize,
    ) -> CachingResolver<MockResolver> {
        CachingResolver::with_clock_and_max_entries(
            mock,
            clock.clone() as Arc<dyn DnsClock>,
            max_entries,
        )
    }

    #[test]
    fn dns_name_accepts_and_normalizes() {
        assert_eq!(name("Example.COM").as_str(), "example.com");
        assert_eq!(name("example.com.").as_str(), "example.com");
        assert_eq!(
            name("sel._domainkey.Example.com").as_str(),
            "sel._domainkey.example.com"
        );
        assert_eq!(name("_dmarc.example.com").labels().count(), 3);
        assert_eq!(
            name("example.com")
                .prepend_label("_dmarc")
                .expect("prepend"),
            name("_dmarc.example.com")
        );
        assert_eq!(name("a-b0.example.com").as_str(), "a-b0.example.com");
        let label63 = format!("{}.com", "a".repeat(63));
        assert!(DnsName::parse(&label63).is_ok());
    }

    #[test]
    fn dns_name_rejects_invalid_input() {
        let too_long = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "a".repeat(63),
            "a".repeat(63),
            "a".repeat(62)
        );
        let cases = [
            "".to_string(),
            ".".to_string(),
            "..".to_string(),
            ".example.com".to_string(),
            "example..com".to_string(),
            "example.com..".to_string(),
            "-bad.example.com".to_string(),
            "bad-.example.com".to_string(),
            "bad name.example.com".to_string(),
            "bad*.example.com".to_string(),
            "bad/name.example.com".to_string(),
            "caf\u{e9}.example.com".to_string(),
            "bad\0.example.com".to_string(),
            format!("{}.com", "a".repeat(64)),
            too_long,
        ];
        for case in &cases {
            assert!(
                DnsName::parse(case).is_err(),
                "expected rejection of {case:?}"
            );
        }
        // Error text must not echo the rejected input.
        let err = DnsName::parse("bad name.example.com").expect_err("rejected");
        assert!(!err.to_string().contains("bad name"));
    }

    #[test]
    fn txt_record_concatenates_strings() {
        let record = TxtRecord {
            strings: vec![b"v=DKIM1; ".to_vec(), b"p=KEY".to_vec()],
        };
        assert_eq!(record.concatenated(), b"v=DKIM1; p=KEY");
    }

    #[tokio::test]
    async fn cache_honors_minimum_ttl_clamp() {
        let clock = Arc::new(ManualClock::new(UNIX_EPOCH));
        let mock = MockResolver::new();
        let query = name("sel._domainkey.example.com");
        mock.answer(&query, found(60));
        let resolver = caching(mock.clone(), &clock, 16);

        assert!(resolver.lookup_txt(&query).await.is_ok());
        clock.advance(Duration::from_secs(4 * 60));
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 1);
        clock.advance(Duration::from_secs(2 * 60));
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 2);
    }

    #[tokio::test]
    async fn cache_clamps_long_ttl_to_one_day() {
        let clock = Arc::new(ManualClock::new(UNIX_EPOCH));
        let mock = MockResolver::new();
        let query = name("example.com");
        mock.answer(&query, found(10 * 24 * 60 * 60));
        let resolver = caching(mock.clone(), &clock, 16);

        assert!(resolver.lookup_txt(&query).await.is_ok());
        clock.advance(Duration::from_secs(23 * 60 * 60));
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 1);
        clock.advance(Duration::from_secs(2 * 60 * 60));
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 2);
    }

    #[tokio::test]
    async fn cache_uses_fixed_ttl_for_no_records() {
        let clock = Arc::new(ManualClock::new(UNIX_EPOCH));
        let mock = MockResolver::new();
        let query = name("missing.example.com");
        mock.answer(
            &query,
            TxtAnswer::NoRecords {
                ttl: Duration::from_secs(3600),
            },
        );
        let resolver = caching(mock.clone(), &clock, 16);

        assert!(matches!(
            resolver.lookup_txt(&query).await,
            Ok(TxtAnswer::NoRecords { .. })
        ));
        clock.advance(Duration::from_secs(4 * 60));
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 1);
        clock.advance(Duration::from_secs(2 * 60));
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 2);
    }

    #[tokio::test]
    async fn cache_never_stores_errors() {
        let clock = Arc::new(ManualClock::new(UNIX_EPOCH));
        let mock = MockResolver::new();
        let query = name("example.com");
        mock.error(&query, DnsError::Unavailable)
            .answer(&query, found(300));
        let resolver = caching(mock.clone(), &clock, 16);

        assert_eq!(
            resolver.lookup_txt(&query).await,
            Err(DnsError::Unavailable)
        );
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 2);
        assert!(resolver.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 2);
    }

    #[tokio::test]
    async fn cache_evicts_soonest_expiring_when_full() {
        let clock = Arc::new(ManualClock::new(UNIX_EPOCH));
        let mock = MockResolver::new();
        let short = name("short.example.com");
        let long = name("long.example.com");
        let other = name("other.example.com");
        mock.answer(&short, found(300));
        mock.answer(&long, found(86_400));
        mock.answer(&other, found(300));
        let resolver = caching(mock.clone(), &clock, 2);

        assert!(resolver.lookup_txt(&short).await.is_ok());
        assert!(resolver.lookup_txt(&long).await.is_ok());
        assert!(resolver.lookup_txt(&other).await.is_ok());
        assert_eq!(resolver.cached_len(), 2);
        // `short` had the soonest expiry, so it was the one evicted.
        assert!(resolver.lookup_txt(&long).await.is_ok());
        assert_eq!(mock.calls_for(&long), 1);
        assert!(resolver.lookup_txt(&short).await.is_ok());
        assert_eq!(mock.calls_for(&short), 2);
    }

    #[tokio::test]
    async fn mock_resolver_counts_calls_and_requires_scripting() {
        let mock = MockResolver::new();
        let query = name("example.com");
        assert_eq!(mock.lookup_txt(&query).await, Err(DnsError::Unavailable));
        mock.answer(&query, found(300));
        assert!(mock.lookup_txt(&query).await.is_ok());
        assert_eq!(mock.call_count(), 2);
        assert_eq!(mock.calls_for(&query), 2);
        assert_eq!(mock.calls_for(&name("other.example.com")), 0);
    }

    #[tokio::test]
    async fn unsupported_resolver_reports_unsupported() {
        let resolver = UnsupportedResolver;
        assert_eq!(
            resolver.lookup_txt(&name("example.com")).await,
            Err(DnsError::Unsupported)
        );
    }
}
