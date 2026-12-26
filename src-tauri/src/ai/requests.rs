//! Native request authority: cancellation, concurrency, conservative spending
//! reservations, and a bounded, content-free provenance journal. Device-local.
use super::manifest::{fingerprint, ContextManifest};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    future::Future,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::{watch, Semaphore};

pub const MAX_CONCURRENT: usize = 2;
pub const MAX_PENDING: usize = 8;
pub const QUEUE_SECONDS: u64 = 30;
pub const TOTAL_SECONDS: u64 = 150;
pub const MAX_TRANSIENT_RETRIES: usize = 2;
pub const MAX_RETRY_SECONDS: u64 = 5;
pub const MAX_RECORDS: usize = 500;
pub const RETENTION_DAYS: i64 = 30;
pub const MAX_JOURNAL_BYTES: usize = 8 * 1024 * 1024;
const MAX_CANCELLED: usize = 1000;
const CANCEL_RETENTION_SECONDS: i64 = 300;
const INPUT_FRAMING_TOKENS: usize = 1024;

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelPrice {
    pub input_per_million: f64,
    pub output_per_million: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_per_million: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_per_million: Option<f64>,
}
impl ModelPrice {
    fn valid(&self) -> bool {
        [
            Some(self.input_per_million),
            Some(self.output_per_million),
            self.cache_read_per_million,
            self.cache_write_per_million,
        ]
        .iter()
        .all(|value| value.is_none_or(|v| v.is_finite() && v >= 0.0 && v <= 1_000_000.0))
    }
    fn cost(&self, input: u64, output: u64) -> f64 {
        (input as f64 * self.input_per_million + output as f64 * self.output_per_million)
            / 1_000_000.0
    }
    /// Cost with prompt-cache tokens priced separately. An unpriced cache
    /// rate falls back to the provider's usual discount on the input rate:
    /// Anthropic reads at 10% and writes at 125%, OpenAI and Fireworks read
    /// at 50%, and every other provider bills cache tokens at the input
    /// rate. `provider` is the settings identifier (`AiProvider::id`).
    pub fn cost_for_usage(
        &self,
        provider: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        cache_write: u64,
    ) -> f64 {
        let cache_read_rate = self
            .cache_read_per_million
            .unwrap_or_else(|| match provider {
                "anthropic" => self.input_per_million * 0.1,
                "openai" | "fireworks" => self.input_per_million * 0.5,
                _ => self.input_per_million,
            });
        let cache_write_rate = self
            .cache_write_per_million
            .unwrap_or_else(|| match provider {
                "anthropic" => self.input_per_million * 1.25,
                _ => self.input_per_million,
            });
        (input as f64 * self.input_per_million
            + output as f64 * self.output_per_million
            + cache_read as f64 * cache_read_rate
            + cache_write as f64 * cache_write_rate)
            / 1_000_000.0
    }
}

/// The storage key for a model's price. A custom endpoint's prices are
/// scoped to that endpoint (`custom:<id>:<model>`); anything else, including
/// a bare custom endpoint with no id, keys by provider alone.
pub fn price_key(provider: &str, custom_endpoint_id: Option<&str>, model: &str) -> String {
    if provider == "custom" {
        if let Some(id) = custom_endpoint_id.map(str::trim).filter(|s| !s.is_empty()) {
            return format!("custom:{id}:{model}");
        }
    }
    format!("{provider}:{model}")
}

/// The slot a provider's catalog prices live under: `custom:<id>` for a
/// named custom endpoint, the bare provider id otherwise.
pub fn provider_slot(provider: &str, custom_endpoint_id: Option<&str>) -> String {
    if provider == "custom" {
        if let Some(id) = custom_endpoint_id.map(str::trim).filter(|s| !s.is_empty()) {
            return format!("custom:{id}");
        }
    }
    provider.to_string()
}

fn slot_contains_key(slot: &str, key: &str) -> bool {
    if slot == "custom" {
        // Bare custom keys are `custom:<model>`; `custom:<id>:<model>` keys
        // belong to a named endpoint's slot and must survive a bare
        // replacement. Model ids here carry no second colon.
        return key
            .strip_prefix("custom:")
            .is_some_and(|rest| !rest.contains(':'));
    }
    key.starts_with(&format!("{slot}:"))
}
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestControl {
    pub request_id: String,
    pub price: Option<ModelPrice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_endpoint_id: Option<String>,
}
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestPolicy {
    pub daily_budget_usd: Option<f64>,
}
impl RequestPolicy {
    fn validate(&self) -> Result<(), String> {
        if self
            .daily_budget_usd
            .is_some_and(|value| !value.is_finite() || value <= 0.0 || value > 1_000_000.0)
        {
            return Err("Enter a positive daily AI budget, or leave it blank".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestRecord {
    pub attempt_id: String,
    pub request_id: String,
    pub at: String,
    pub feature: String,
    pub provider: String,
    pub model: String,
    pub endpoint_revision: String,
    pub prompt_version: u32,
    pub schema_version: u32,
    pub prompt_revision: String,
    pub schema_revision: Option<String>,
    pub context: ContextManifest,
    pub response_revision: Option<String>,
    pub outcome: String,
    pub request_outcome: String,
    pub charged_usd: f64,
    pub price: Option<ModelPrice>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRequest {
    pub request_id: String,
    pub feature: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestSnapshot {
    pub policy: RequestPolicy,
    pub day: String,
    pub charged_usd: f64,
    pub active: Vec<ActiveRequest>,
    pub records: Vec<RequestRecord>,
    pub max_concurrent: usize,
    pub max_pending: usize,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    policy: RequestPolicy,
    day: String,
    charged_usd: f64,
    records: Vec<RequestRecord>,
    #[serde(default)]
    user_prices: HashMap<String, ModelPrice>,
    #[serde(default)]
    catalog_prices: HashMap<String, ModelPrice>,
    #[serde(default)]
    catalog_refreshed_at: HashMap<String, i64>,
}

/// The native price tables `requests::Runtime` resolves request prices
/// from, keyed by [`price_key`]; `catalog_refreshed_at` is keyed by
/// [`provider_slot`] with a Unix timestamp per slot.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiModelPricesSnapshot {
    pub user_prices: HashMap<String, ModelPrice>,
    pub catalog_prices: HashMap<String, ModelPrice>,
    pub catalog_refreshed_at: HashMap<String, i64>,
}
struct State {
    saved: Saved,
    path: Option<PathBuf>,
    unavailable: bool,
    sizes: Vec<usize>,
    encoded: Vec<Arc<Vec<u8>>>,
    journal_bytes: usize,
    active: HashMap<String, (String, watch::Sender<bool>)>,
    cancelled: HashMap<String, i64>,
}
#[derive(Clone)]
pub struct Runtime {
    state: Arc<Mutex<State>>,
    permits: Arc<Semaphore>,
    write_gate: Arc<Mutex<()>>,
}
pub static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| Runtime::new());
#[derive(Clone)]
struct Running {
    id: String,
    price: Option<ModelPrice>,
    custom_endpoint_id: Option<String>,
    runtime: Runtime,
    latest: Arc<Mutex<Option<RequestRecord>>>,
}
tokio::task_local! { static RUNNING: Running; }
fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}
impl State {
    /// The stored price for a request: the user's own entry for the exact
    /// key, then the legacy bare-custom entry, then the catalog's, with the
    /// same legacy fallback between the user and catalog tables.
    fn resolve_price(
        &self,
        provider: &str,
        custom_endpoint_id: Option<&str>,
        model: &str,
    ) -> Option<ModelPrice> {
        let key = price_key(provider, custom_endpoint_id, model);
        if let Some(price) = self.saved.user_prices.get(&key) {
            return Some(price.clone());
        }
        let legacy = (provider == "custom"
            && custom_endpoint_id
                .map(str::trim)
                .is_some_and(|s| !s.is_empty()))
        .then(|| format!("custom:{model}"));
        if let Some(legacy) = &legacy {
            if let Some(price) = self.saved.user_prices.get(legacy) {
                return Some(price.clone());
            }
        }
        if let Some(price) = self.saved.catalog_prices.get(&key) {
            return Some(price.clone());
        }
        legacy.and_then(|legacy| self.saved.catalog_prices.get(&legacy).cloned())
    }
    fn prune(&mut self) {
        if self.saved.day != today() {
            self.saved.day = today();
            self.saved.charged_usd = 0.0;
        }
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(RETENTION_DAYS)).to_rfc3339();
        let mut index = 0;
        while index < self.saved.records.len() {
            if self.saved.records[index].at < cutoff {
                self.remove_record(index);
            } else {
                index += 1;
            }
        }
        while self.saved.records.len() > MAX_RECORDS
            || self.journal_bytes + 1024 > MAX_JOURNAL_BYTES
        {
            if self.saved.records.is_empty() {
                break;
            }
            self.remove_record(0);
        }
        let cutoff = chrono::Utc::now().timestamp() - CANCEL_RETENTION_SECONDS;
        self.cancelled.retain(|_, at| *at >= cutoff);
    }
    fn rebuild_sizes(&mut self) {
        self.encoded = self
            .saved
            .records
            .iter()
            .map(|record| Arc::new(serde_json::to_vec(record).expect("record JSON")))
            .collect();
        self.sizes = self.encoded.iter().map(|bytes| bytes.len() + 1).collect();
        self.journal_bytes = self.sizes.iter().sum();
    }
    fn resize_request(&mut self, id: &str) {
        for (index, record) in self.saved.records.iter().enumerate() {
            if record.request_id == id {
                let bytes = Arc::new(serde_json::to_vec(record).expect("record JSON"));
                let size = bytes.len() + 1;
                self.journal_bytes = self.journal_bytes - self.sizes[index] + size;
                self.sizes[index] = size;
                self.encoded[index] = bytes;
            }
        }
    }
    fn remove_record(&mut self, index: usize) {
        self.saved.records.remove(index);
        self.encoded.remove(index);
        self.journal_bytes -= self.sizes.remove(index);
    }
}

impl Runtime {
    pub(crate) fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                saved: Saved::default(),
                path: None,
                unavailable: false,
                sizes: Vec::new(),
                encoded: Vec::new(),
                journal_bytes: 0,
                active: HashMap::new(),
                cancelled: HashMap::new(),
            })),
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT)),
            write_gate: Arc::new(Mutex::new(())),
        }
    }
    // Callers hold write_gate to order durable mutations. Readers/cancellation
    // use only state, which is released before encoding, writing and fsync.
    fn persist(&self, mut state: std::sync::MutexGuard<'_, State>) -> Result<(), String> {
        state.prune();
        if state.unavailable {
            return Err("AI request controls are unavailable".into());
        }
        let path = state.path.clone();
        let header = serde_json::json!({"policy":state.saved.policy,"day":state.saved.day,"chargedUsd":state.saved.charged_usd,"userPrices":state.saved.user_prices,"catalogPrices":state.saved.catalog_prices,"catalogRefreshedAt":state.saved.catalog_refreshed_at});
        let encoded = state.encoded.clone();
        drop(state);
        let Some(path) = path else {
            return Ok(());
        };
        let result = (|| {
            let mut header =
                serde_json::to_vec(&header).map_err(|_| "Could not save AI request controls")?;
            header.pop();
            header.extend_from_slice(b",\"records\":[");
            let temporary = path.with_extension("tmp");
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            use std::io::Write;
            let mut file = options
                .open(&temporary)
                .map_err(|_| "Could not save AI request controls")?;
            {
                let mut writer = std::io::BufWriter::new(&mut file);
                writer
                    .write_all(&header)
                    .map_err(|_| "Could not save AI request controls")?;
                for (index, bytes) in encoded.iter().enumerate() {
                    if index > 0 {
                        writer
                            .write_all(b",")
                            .map_err(|_| "Could not save AI request controls")?;
                    }
                    writer
                        .write_all(bytes)
                        .map_err(|_| "Could not save AI request controls")?;
                }
                writer
                    .write_all(b"]}")
                    .and_then(|_| writer.flush())
                    .map_err(|_| "Could not save AI request controls")?;
            }
            file.sync_all()
                .map_err(|_| "Could not save AI request controls")?;
            std::fs::rename(temporary, path).map_err(|_| "Could not save AI request controls")
        })()
        .map_err(str::to_string);
        if result.is_err() {
            self.state.lock().unwrap().unavailable = true;
        }
        result
    }
    pub fn initialize(&self, path: PathBuf) -> Result<(), String> {
        let _write = self.write_gate.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        state.path = Some(path.clone());
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Saved>(&bytes) {
                Ok(saved)
                    if saved.policy.validate().is_ok()
                        && saved.charged_usd.is_finite()
                        && saved.charged_usd >= 0.0
                        && saved.user_prices.values().all(|price| price.valid())
                        && saved.catalog_prices.values().all(|price| price.valid()) =>
                {
                    state.saved = saved
                }
                _ => {
                    state.unavailable = true;
                    return Err(
                        "AI request controls are unreadable; AI requests are disabled".into(),
                    );
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                state.unavailable = true;
                return Err(
                    "AI request controls could not be read; AI requests are disabled".into(),
                );
            }
        }
        state.path = Some(path);
        // Reservations for interrupted requests remain charged after a restart.
        for record in &mut state.saved.records {
            if record.request_outcome == "running" {
                record.request_outcome = "interrupted".into();
            }
        }
        state.rebuild_sizes();
        self.persist(state)
    }
    pub fn snapshot(&self) -> Result<RequestSnapshot, String> {
        self.snapshot_limit(MAX_RECORDS)
    }
    pub fn snapshot_limit(&self, limit: usize) -> Result<RequestSnapshot, String> {
        let mut state = self.state.lock().unwrap();
        state.prune();
        if state.unavailable {
            return Err("AI request controls are unavailable".into());
        }
        Ok(RequestSnapshot {
            policy: state.saved.policy.clone(),
            day: state.saved.day.clone(),
            charged_usd: state.saved.charged_usd,
            active: state
                .active
                .iter()
                .map(|(id, (feature, _))| ActiveRequest {
                    request_id: id.clone(),
                    feature: feature.clone(),
                })
                .collect(),
            records: state
                .saved
                .records
                .iter()
                .rev()
                .take(limit)
                .cloned()
                .collect(),
            max_concurrent: MAX_CONCURRENT,
            max_pending: MAX_PENDING,
        })
    }
    /// A copy of the native user and catalog price tables.
    pub fn prices_snapshot(&self) -> Result<AiModelPricesSnapshot, String> {
        let state = self.state.lock().unwrap();
        if state.unavailable {
            return Err("AI request controls are unavailable".into());
        }
        Ok(AiModelPricesSnapshot {
            user_prices: state.saved.user_prices.clone(),
            catalog_prices: state.saved.catalog_prices.clone(),
            catalog_refreshed_at: state.saved.catalog_refreshed_at.clone(),
        })
    }
    /// Saves (or with `None`, clears) the user's own price for one model.
    /// The override wins over every catalog price at reservation time.
    pub fn set_user_price(
        &self,
        provider: &str,
        custom_endpoint_id: Option<&str>,
        model: &str,
        price: Option<ModelPrice>,
    ) -> Result<(), String> {
        if provider.trim().is_empty() || model.trim().is_empty() {
            return Err("Invalid AI model name".into());
        }
        if price.as_ref().is_some_and(|price| !price.valid()) {
            return Err("Invalid AI model prices".into());
        }
        let key = price_key(provider, custom_endpoint_id, model);
        let _write = self.write_gate.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        if state.unavailable {
            return Err("AI request controls are unavailable".into());
        }
        match price {
            Some(price) => {
                state.saved.user_prices.insert(key, price);
            }
            None => {
                state.saved.user_prices.remove(&key);
            }
        }
        self.persist(state)
    }
    /// Replaces the catalog prices held for one provider slot with `prices`
    /// (keyed by [`price_key`]) and stamps the slot's refresh time. Keys
    /// outside the slot are kept; replacing the bare `custom` slot never
    /// wipes a named endpoint's `custom:<id>:` keys, while still storing
    /// bare-custom model ids that contain colons (e.g. `llama3:8b`).
    pub fn set_catalog_prices(
        &self,
        provider: &str,
        custom_endpoint_id: Option<&str>,
        prices: HashMap<String, ModelPrice>,
    ) -> Result<(), String> {
        if provider.trim().is_empty() {
            return Err("Invalid AI provider".into());
        }
        if prices.values().any(|price| !price.valid()) {
            return Err("Invalid AI model prices".into());
        }
        let slot = provider_slot(provider, custom_endpoint_id);
        let slot_prefix = format!("{slot}:");
        let _write = self.write_gate.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        if state.unavailable {
            return Err("AI request controls are unavailable".into());
        }
        state
            .saved
            .catalog_prices
            .retain(|key, _| !slot_contains_key(&slot, key));
        for (key, price) in prices {
            if key.starts_with(&slot_prefix) {
                state.saved.catalog_prices.insert(key, price);
            }
        }
        state
            .saved
            .catalog_refreshed_at
            .insert(slot, chrono::Utc::now().timestamp());
        self.persist(state)
    }
    /// Imports price entries the caller still holds (for example a legacy
    /// webview store) without clobbering entries native storage already
    /// has. Invalid entries are skipped. Persists only when something was
    /// inserted.
    pub fn sync_prices(
        &self,
        user_prices: HashMap<String, ModelPrice>,
        catalog_prices: HashMap<String, ModelPrice>,
    ) -> Result<(), String> {
        let _write = self.write_gate.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        if state.unavailable {
            return Err("AI request controls are unavailable".into());
        }
        let mut changed = false;
        for (key, price) in user_prices {
            if price.valid() && !state.saved.user_prices.contains_key(&key) {
                state.saved.user_prices.insert(key, price);
                changed = true;
            }
        }
        for (key, price) in catalog_prices {
            if price.valid() && !state.saved.catalog_prices.contains_key(&key) {
                state.saved.catalog_prices.insert(key, price);
                changed = true;
            }
        }
        if changed {
            self.persist(state)
        } else {
            Ok(())
        }
    }
    pub fn configure(&self, policy: RequestPolicy) -> Result<(), String> {
        policy.validate()?;
        let _write = self.write_gate.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        state.saved.policy = policy;
        self.persist(state)
    }
    /// Explicit recovery preserves the corrupt file and requires acknowledgement
    /// that today's unknown reservations cannot be reconstructed.
    pub fn recover(&self) -> Result<(), String> {
        let _write = self.write_gate.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        if !state.active.is_empty() {
            return Err("Wait for active AI requests before recovery".into());
        }
        if !state.unavailable {
            return Err("AI controls do not need recovery".into());
        }
        if let Some(path) = &state.path {
            if path.exists() {
                std::fs::rename(
                    path,
                    path.with_extension(format!("unreadable-{}", uuid::Uuid::new_v4())),
                )
                .map_err(|_| "Could not preserve unreadable AI controls")?;
            }
        }
        state.saved = Saved::default();
        state.rebuild_sizes();
        state.unavailable = false;
        self.persist(state)
    }
    pub fn cancel(&self, id: &str) -> Result<(), String> {
        uuid::Uuid::parse_str(id).map_err(|_| "Invalid AI request ID")?;
        let mut state = self.state.lock().unwrap();
        state.prune();
        if let Some((_, cancel)) = state.active.get(id) {
            cancel.send_replace(true);
        } else {
            if state.cancelled.len() == MAX_CANCELLED {
                return Err("Too many pending cancellations".into());
            }
            state
                .cancelled
                .insert(id.into(), chrono::Utc::now().timestamp());
        }
        Ok(())
    }
    pub async fn run<T>(
        &self,
        feature: &str,
        control: Option<RequestControl>,
        future: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        self.run_recorded(feature, control, Box::pin(future))
            .await
            .map(|(value, _)| value)
    }
    pub async fn run_recorded<T>(
        &self,
        feature: &str,
        control: Option<RequestControl>,
        future: impl Future<Output = Result<T, String>>,
    ) -> Result<(T, Option<RequestRecord>), String> {
        let control = control.unwrap_or_else(|| RequestControl {
            request_id: uuid::Uuid::new_v4().to_string(),
            price: None,
            custom_endpoint_id: None,
        });
        uuid::Uuid::parse_str(&control.request_id).map_err(|_| "Invalid AI request ID")?;
        if control.price.as_ref().is_some_and(|price| !price.valid()) {
            return Err("Invalid AI model prices".into());
        }
        let (cancel, mut cancelled) = watch::channel(false);
        {
            let mut state = self.state.lock().unwrap();
            state.prune();
            if state.unavailable {
                return Err("AI request controls are unavailable; no request was sent".into());
            }
            if state.cancelled.contains_key(&control.request_id) {
                return Err("AI request cancelled".into());
            }
            if state.active.len() >= MAX_PENDING {
                return Err("Too many AI requests; wait for one to finish".into());
            }
            if state.active.contains_key(&control.request_id) {
                return Err("This AI request is already running".into());
            }
            state
                .active
                .insert(control.request_id.clone(), (feature.into(), cancel));
        }
        let latest = Arc::new(Mutex::new(None));
        let mut guard = RequestGuard {
            runtime: self.clone(),
            id: control.request_id.clone(),
            outcome: "cancelled",
        };
        let operation = async {
            let _permit = tokio::time::timeout(
                Duration::from_secs(QUEUE_SECONDS),
                self.permits.clone().acquire_owned(),
            )
            .await
            .map_err(|_| "AI request queue is busy; try again".to_string())?
            .map_err(|_| "AI request queue is unavailable".to_string())?;
            RUNNING
                .scope(
                    Running {
                        id: control.request_id,
                        price: control.price,
                        custom_endpoint_id: control.custom_endpoint_id,
                        runtime: self.clone(),
                        latest: latest.clone(),
                    },
                    async {
                        tokio::time::timeout(Duration::from_secs(TOTAL_SECONDS), future)
                            .await
                            .map_err(|_| "AI request timed out".to_string())?
                    },
                )
                .await
        };
        let result = tokio::select! {
            biased;
            _ = async { while !*cancelled.borrow_and_update() { if cancelled.changed().await.is_err() { break; } } } => Err("AI request cancelled".to_string()),
            result = operation => result,
        };
        guard.outcome = if result.is_ok() {
            "succeeded"
        } else if result
            .as_ref()
            .err()
            .is_some_and(|error| error == "AI request cancelled")
        {
            "cancelled"
        } else {
            "failed"
        };
        if let Some(record) = latest.lock().unwrap().as_mut() {
            record.request_outcome = guard.outcome.into();
        }
        result.map(|value| (value, latest.lock().unwrap().clone()))
    }
    pub fn reserve(
        &self,
        record: RequestRecord,
        input_bytes: usize,
        output_tokens: usize,
    ) -> Result<Reservation, String> {
        let running = RUNNING
            .try_with(Clone::clone)
            .map_err(|_| "AI request has no native lifecycle")?;
        // The caller's price wins; otherwise the native tables resolve one
        // for this provider, endpoint, and model under the lock.
        let (effective_price, has_budget) = {
            let state = self.state.lock().unwrap();
            (
                running.price.clone().or_else(|| {
                    state.resolve_price(
                        &record.provider,
                        running.custom_endpoint_id.as_deref(),
                        &record.model,
                    )
                }),
                state.saved.policy.daily_budget_usd.is_some(),
            )
        };
        // UTF-8 bytes are a conservative estimate for supported text tokenizers;
        // framing/schema overhead and the full output allowance are reserved too.
        let estimate = effective_price.as_ref().map(|price| {
            price.cost(
                input_bytes.saturating_add(INPUT_FRAMING_TOKENS) as u64,
                output_tokens as u64,
            )
        });
        if has_budget && estimate.is_none() {
            return Err(
                "Set this model's input and output prices before using the daily AI budget".into(),
            );
        }
        self.reserve_amount(
            record,
            estimate.unwrap_or(0.0),
            running.id,
            effective_price,
            Some(running.latest),
        )
    }

    /// Reserves an explicit estimated USD amount against the daily AI budget
    /// without requiring token-based task-local pricing (used for audio uploads).
    pub fn reserve_fixed_cost(
        &self,
        record: RequestRecord,
        estimated_usd: f64,
    ) -> Result<Reservation, String> {
        if !estimated_usd.is_finite() || estimated_usd < 0.0 {
            return Err("Invalid estimated AI cost".into());
        }
        let request_id = if record.request_id.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            record.request_id.clone()
        };
        self.reserve_amount(record, estimated_usd, request_id, None, None)
    }

    fn reserve_amount(
        &self,
        mut record: RequestRecord,
        reserved: f64,
        request_id: String,
        price: Option<ModelPrice>,
        latest: Option<Arc<Mutex<Option<RequestRecord>>>>,
    ) -> Result<Reservation, String> {
        let _write = self.write_gate.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        state.prune();
        if state
            .saved
            .policy
            .daily_budget_usd
            .is_some_and(|cap| state.saved.charged_usd + reserved > cap)
        {
            return Err("This request would exceed today's estimated AI budget".into());
        }
        record.request_id = request_id;
        record.price = price;
        let provider = record.provider.clone();
        record.charged_usd = reserved;
        state.saved.charged_usd += reserved;
        let bytes = Arc::new(serde_json::to_vec(&record).expect("record JSON"));
        let size = bytes.len() + 1;
        state.encoded.push(bytes);
        state.journal_bytes += size;
        state.sizes.push(size);
        state.saved.records.push(record.clone());
        let day = state.saved.day.clone();
        self.persist(state)?;
        let latest = latest.unwrap_or_else(|| Arc::new(Mutex::new(None)));
        *latest.lock().unwrap() = Some(record.clone());
        Ok(Reservation {
            runtime: self.clone(),
            latest,
            request_id: record.request_id,
            attempt_id: record.attempt_id,
            reserved,
            day,
            price: record.price,
            provider,
        })
    }
}
struct RequestGuard {
    runtime: Runtime,
    id: String,
    outcome: &'static str,
}
impl Drop for RequestGuard {
    fn drop(&mut self) {
        let _write = self.runtime.write_gate.lock().unwrap();
        let mut state = self.runtime.state.lock().unwrap();
        state.active.remove(&self.id);
        for record in &mut state.saved.records {
            if record.request_id == self.id {
                record.request_outcome = self.outcome.into();
            }
        }
        state.resize_request(&self.id);
        let _ = self.runtime.persist(state);
    }
}
pub struct Reservation {
    runtime: Runtime,
    latest: Arc<Mutex<Option<RequestRecord>>>,
    request_id: String,
    attempt_id: String,
    reserved: f64,
    day: String,
    price: Option<ModelPrice>,
    provider: String,
}
impl Reservation {
    pub fn failed(self, outcome: &str) -> Result<(), String> {
        let _write = self.runtime.write_gate.lock().unwrap();
        let mut state = self.runtime.state.lock().unwrap();
        if let Some(record) = state
            .saved
            .records
            .iter_mut()
            .rev()
            .find(|record| record.attempt_id == self.attempt_id)
        {
            record.outcome = outcome.into();
        }
        if let Some(record) = self.latest.lock().unwrap().as_mut() {
            record.outcome = outcome.into();
        }
        state.resize_request(&self.request_id);
        self.runtime.persist(state)
    }
    pub fn finish(
        self,
        body: &str,
        input: u64,
        output: u64,
        reported_cost: Option<f64>,
        has_usage: bool,
        outcome: &str,
    ) -> Result<(), String> {
        self.finish_with_cache(body, input, output, 0, 0, reported_cost, has_usage, outcome)
    }
    /// Like [`Reservation::finish`], settling cache-read and cache-write
    /// tokens at their own rates when no provider-reported cost arrived.
    pub fn finish_with_cache(
        self,
        body: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        cache_write: u64,
        reported_cost: Option<f64>,
        has_usage: bool,
        outcome: &str,
    ) -> Result<(), String> {
        let actual = reported_cost
            .or_else(|| {
                if has_usage {
                    self.price.as_ref().map(|price| {
                        price.cost_for_usage(&self.provider, input, output, cache_read, cache_write)
                    })
                } else {
                    None
                }
            })
            .unwrap_or(self.reserved);
        let _write = self.runtime.write_gate.lock().unwrap();
        let mut state = self.runtime.state.lock().unwrap();
        if state.saved.day == self.day {
            state.saved.charged_usd = (state.saved.charged_usd - self.reserved).max(0.0) + actual;
        }
        if let Some(record) = state.saved.records.iter_mut().rev().find(|record| {
            record.request_id == self.request_id && record.attempt_id == self.attempt_id
        }) {
            record.response_revision = Some(fingerprint(body.as_bytes()));
            record.outcome = outcome.into();
            record.charged_usd = actual;
        }
        if let Some(record) = self.latest.lock().unwrap().as_mut() {
            record.response_revision = Some(fingerprint(body.as_bytes()));
            record.outcome = outcome.into();
            record.charged_usd = actual;
        }
        state.resize_request(&self.request_id);
        self.runtime.persist(state)
    }
}
pub fn running() -> bool {
    RUNNING.try_with(|_| ()).is_ok()
}

pub fn reserve_current(
    record: RequestRecord,
    input_bytes: usize,
    output_tokens: usize,
) -> Result<Reservation, String> {
    RUNNING
        .try_with(|running| running.runtime.reserve(record, input_bytes, output_tokens))
        .map_err(|_| "AI request has no native lifecycle")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::manifest::{PreparedContext, SourceScope};
    fn control(price: Option<ModelPrice>) -> RequestControl {
        RequestControl {
            request_id: uuid::Uuid::new_v4().to_string(),
            price,
            custom_endpoint_id: None,
        }
    }
    fn priced(input: f64, output: f64) -> ModelPrice {
        ModelPrice {
            input_per_million: input,
            output_per_million: output,
            cache_read_per_million: None,
            cache_write_per_million: None,
        }
    }
    fn record() -> RequestRecord {
        RequestRecord {
            attempt_id: uuid::Uuid::new_v4().to_string(),
            request_id: String::new(),
            at: chrono::Utc::now().to_rfc3339(),
            feature: "brief".into(),
            provider: "custom".into(),
            model: "test".into(),
            endpoint_revision: fingerprint(b"test endpoint"),
            prompt_version: 1,
            schema_version: 1,
            prompt_revision: fingerprint(b"system"),
            schema_revision: Some(fingerprint(b"schema")),
            context: PreparedContext::new(
                r#"{"messages":[{"sourceMessageId":"m1","bodyText":"PRIVATE_MAIL_TEXT"}]}"#,
                SourceScope::default(),
            )
            .unwrap()
            .manifest,
            response_revision: None,
            outcome: "dispatched".into(),
            request_outcome: "running".into(),
            charged_usd: 0.0,
            price: None,
        }
    }
    #[tokio::test]
    async fn bounded_queue_and_cancellation_cover_running_waiting_and_not_yet_registered_work() {
        let runtime = Runtime::new();
        let mut tasks = Vec::new();
        let controls: Vec<_> = (0..MAX_PENDING).map(|_| control(None)).collect();
        let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for config in &controls {
            let runtime = runtime.clone();
            let config = config.clone();
            let started = started.clone();
            tasks.push(tokio::spawn(async move {
                runtime
                    .run("brief", Some(config), async {
                        started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        std::future::pending::<Result<(), String>>().await
                    })
                    .await
            }));
        }
        for _ in 0..50 {
            if runtime.snapshot().unwrap().active.len() == MAX_PENDING {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(runtime.snapshot().unwrap().active.len(), MAX_PENDING);
        assert_eq!(
            started.load(std::sync::atomic::Ordering::SeqCst),
            MAX_CONCURRENT
        );
        let excess = runtime
            .run("brief", None, async { Ok(()) })
            .await
            .unwrap_err();
        assert!(excess.contains("Too many"));
        runtime
            .cancel(&controls[MAX_PENDING - 1].request_id)
            .unwrap();
        for config in &controls {
            runtime.cancel(&config.request_id).unwrap();
        }
        for task in tasks {
            assert_eq!(task.await.unwrap().unwrap_err(), "AI request cancelled");
        }
        assert!(runtime.snapshot().unwrap().active.is_empty());
        let config = control(None);
        runtime.cancel(&config.request_id).unwrap();
        assert_eq!(
            runtime
                .run("brief", Some(config), async {
                    panic!("cancelled work ran");
                    #[allow(unreachable_code)]
                    Ok::<_, String>(())
                })
                .await
                .unwrap_err(),
            "AI request cancelled"
        );
        assert_eq!(
            started.load(std::sync::atomic::Ordering::SeqCst),
            MAX_CONCURRENT
        );
    }
    #[tokio::test(start_paused = true)]
    async fn native_deadlines_release_the_slot_and_do_not_leave_orphan_work() {
        let runtime = Runtime::new();
        let result = runtime
            .run("brief", None, async {
                tokio::time::sleep(Duration::from_secs(TOTAL_SECONDS + 1)).await;
                Ok(())
            })
            .await;
        assert_eq!(result.unwrap_err(), "AI request timed out");
        let permits = runtime
            .permits
            .clone()
            .acquire_many_owned(MAX_CONCURRENT as u32)
            .await
            .unwrap();
        let result = runtime.run("brief", None, async { Ok(()) }).await;
        assert!(result.unwrap_err().contains("queue is busy"));
        drop(permits);
        assert!(runtime.snapshot().unwrap().active.is_empty());
        assert!(runtime.run("brief", None, async { Ok(()) }).await.is_ok());
    }
    #[tokio::test]
    async fn reservations_are_atomic_at_the_exact_budget_boundary_and_require_prices() {
        let price = priced(1.0, 1.0);
        let exact = price.cost((INPUT_FRAMING_TOKENS + 10) as u64, 20);
        for cap in [exact - 0.0000001, exact, exact + 0.0000001] {
            let runtime = Runtime::new();
            runtime
                .configure(RequestPolicy {
                    daily_budget_usd: Some(cap),
                })
                .unwrap();
            let result = runtime
                .run("brief", Some(control(Some(price.clone()))), async {
                    runtime.reserve(record(), 10, 20).map(|_| ())
                })
                .await;
            assert_eq!(result.is_ok(), cap >= exact);
        }
        let runtime = Runtime::new();
        runtime
            .configure(RequestPolicy {
                daily_budget_usd: Some(1.0),
            })
            .unwrap();
        let error = runtime
            .run("brief", None, async {
                runtime.reserve(record(), 10, 20).map(|_| ())
            })
            .await
            .unwrap_err();
        assert!(error.contains("prices"));
        assert_eq!(runtime.snapshot().unwrap().charged_usd, 0.0);

        // Fixed-cost reservations also enforce the boundary and reconcile reported cost.
        let fixed_runtime = Runtime::new();
        fixed_runtime
            .configure(RequestPolicy {
                daily_budget_usd: Some(0.05),
            })
            .unwrap();
        let over = fixed_runtime.reserve_fixed_cost(record(), 0.051);
        assert!(over.is_err());
        let reservation = fixed_runtime.reserve_fixed_cost(record(), 0.05).unwrap();
        reservation
            .finish(r#"{"text":"ok"}"#, 0, 0, Some(0.02), true, "received")
            .unwrap();
        assert!((fixed_runtime.snapshot().unwrap().charged_usd - 0.02).abs() < 1e-12);
    }
    #[tokio::test]
    async fn interrupted_reservations_survive_restart_and_successful_usage_settles_them_without_text(
    ) {
        let directory = crate::test_util::TempDir::named("ai-requests");
        let path = directory.path().join("requests.json");
        let runtime = Runtime::new();
        runtime.initialize(path.clone()).unwrap();
        runtime
            .configure(RequestPolicy {
                daily_budget_usd: Some(1.0),
            })
            .unwrap();
        let price = priced(1.0, 1.0);
        runtime
            .run("brief", Some(control(Some(price.clone()))), async {
                let _reservation = runtime.reserve(record(), 10, 20)?;
                Err::<(), _>("unknown billing".into())
            })
            .await
            .unwrap_err();
        let reserved = runtime.snapshot().unwrap().charged_usd;
        let restored = Runtime::new();
        restored.initialize(path.clone()).unwrap();
        assert_eq!(restored.snapshot().unwrap().charged_usd, reserved);
        restored
            .run("brief", Some(control(Some(price))), async {
                let reservation = restored.reserve(record(), 10, 20)?;
                reservation.finish("PRIVATE_RESPONSE", 3, 4, None, true, "received")
            })
            .await
            .unwrap();
        let snapshot = restored.snapshot().unwrap();
        assert!((snapshot.charged_usd - (reserved + 0.000007)).abs() < 1e-12);
        assert_eq!(snapshot.records[0].request_outcome, "succeeded");
        assert_eq!(snapshot.records[1].request_outcome, "failed");
        let json = std::fs::read_to_string(path).unwrap();
        assert!(!json.contains("PRIVATE_MAIL_TEXT"));
        assert!(!json.contains("PRIVATE_RESPONSE"));
        assert!(snapshot.records[0].response_revision.is_some());
    }
    #[tokio::test]
    async fn result_provenance_survives_journal_eviction_before_completion() {
        let runtime = Runtime::new();
        let (_, provenance) = runtime
            .run_recorded("brief", None, async {
                let reservation = runtime.reserve(record(), 10, 20)?;
                {
                    let mut state = runtime.state.lock().unwrap();
                    state.saved.records.clear();
                    state.rebuild_sizes();
                }
                reservation.finish("response", 1, 2, None, true, "received")?;
                Ok(())
            })
            .await
            .unwrap();
        let provenance = provenance.unwrap();
        assert_eq!(provenance.request_outcome, "succeeded");
        assert_eq!(provenance.outcome, "received");
        assert_eq!(provenance.response_revision, Some(fingerprint(b"response")));
    }

    #[test]
    fn closed_history_does_not_clone_sources_or_encode_records_and_recovery_preserves_original() {
        let runtime = Runtime::new();
        {
            let mut state = runtime.state.lock().unwrap();
            let mut large = record();
            large.context.sources = vec![large.context.sources[0].clone(); 1500];
            for (index, source) in large.context.sources.iter_mut().enumerate() {
                source.path = format!("/messages/{index}/recipients");
            }
            state.saved.records = vec![large; 30];
            state.rebuild_sizes();
            state.prune();
        }
        let held = runtime.write_gate.lock().unwrap();
        let reader = runtime.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            reader.snapshot_limit(0).unwrap();
            reader.cancel(&uuid::Uuid::new_v4().to_string()).unwrap();
            sender.send(()).unwrap();
        });
        let read = receiver.recv_timeout(Duration::from_secs(5));
        drop(held);
        thread.join().unwrap();
        assert!(
            read.is_ok(),
            "status/cancellation waited for the disk writer"
        );
        let cached = runtime.state.lock().unwrap().encoded[0].clone();
        for _ in 0..10 {
            assert!(runtime.snapshot_limit(0).unwrap().records.is_empty());
        }
        assert!(Arc::ptr_eq(
            &cached,
            &runtime.state.lock().unwrap().encoded[0]
        ));
        let directory = crate::test_util::TempDir::named("ai-requests");
        let path = directory.path().join("controls.json");
        std::fs::write(&path, "corrupt original").unwrap();
        let restored = Runtime::new();
        assert!(restored.initialize(path.clone()).is_err());
        restored.recover().unwrap();
        assert!(restored.snapshot().is_ok());
        assert!(std::fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .any(
                |entry| std::fs::read_to_string(entry.path()).ok().as_deref()
                    == Some("corrupt original")
            ));
        let mut value = serde_json::to_value(Saved::default()).unwrap();
        value["futureField"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Saved>(value).is_ok());
    }

    #[test]
    fn journal_count_byte_and_age_bounds_do_not_erase_spending_reservations() {
        let runtime = Runtime::new();
        let mut state = runtime.state.lock().unwrap();
        state.saved.day = today();
        state.saved.charged_usd = 0.5;
        state.saved.records = vec![record(); MAX_RECORDS + 1];
        state.rebuild_sizes();
        state.prune();
        assert_eq!(state.saved.records.len(), MAX_RECORDS);
        let mut large = record();
        large.context.sources = vec![large.context.sources[0].clone(); 2048];
        for source in &mut large.context.sources {
            source.path = "x".repeat(900);
        }
        state.saved.records = vec![large; 8];
        state.rebuild_sizes();
        state.prune();
        assert!(serde_json::to_vec(&state.saved).unwrap().len() <= MAX_JOURNAL_BYTES);
        assert_eq!(state.saved.charged_usd, 0.5);
        for record in &mut state.saved.records {
            record.at = "2000-01-01T00:00:00Z".into();
        }
        state.prune();
        assert!(state.saved.records.is_empty());
        assert_eq!(state.saved.charged_usd, 0.5);
        state.saved.day = "2000-01-01".into();
        state.prune();
        assert_eq!(state.saved.charged_usd, 0.0);
    }

    #[test]
    fn corrupt_or_unwritable_control_storage_fails_closed_and_policy_changes_do_not_reset_spend() {
        let directory = crate::test_util::TempDir::named("ai-requests");
        let path = directory.path().join("requests.json");
        std::fs::write(&path, "broken").unwrap();
        let runtime = Runtime::new();
        assert!(runtime.initialize(path).is_err());
        assert!(runtime.snapshot().is_err());
        let unwritable = Runtime::new();
        assert!(unwritable
            .initialize(directory.path().join("missing").join("controls.json"))
            .is_err());
        assert!(unwritable.snapshot().is_err());
        let runtime = Runtime::new();
        {
            let mut state = runtime.state.lock().unwrap();
            state.saved.day = today();
            state.saved.charged_usd = 0.5;
        }
        runtime
            .configure(RequestPolicy {
                daily_budget_usd: Some(1.0),
            })
            .unwrap();
        assert_eq!(runtime.state.lock().unwrap().saved.charged_usd, 0.5);
        for value in [-1.0, 0.0, f64::NAN, f64::INFINITY] {
            assert!(runtime
                .configure(RequestPolicy {
                    daily_budget_usd: Some(value)
                })
                .is_err());
        }
    }

    #[test]
    fn model_price_validates_cache_rates_and_costs_cache_tokens() {
        let base = priced(2.0, 10.0);
        assert!(base.valid());
        assert!(!ModelPrice {
            cache_read_per_million: Some(-0.1),
            ..base.clone()
        }
        .valid());
        assert!(!ModelPrice {
            cache_write_per_million: Some(f64::NAN),
            ..base.clone()
        }
        .valid());
        assert!(!ModelPrice {
            cache_read_per_million: Some(1_000_001.0),
            ..base.clone()
        }
        .valid());
        assert!(ModelPrice {
            cache_read_per_million: Some(0.0),
            cache_write_per_million: Some(1_000_000.0),
            ..base.clone()
        }
        .valid());
        // Anthropic defaults: read 10% of input, write 125%.
        let anthropic = base.cost_for_usage("anthropic", 1_000_000, 0, 1_000_000, 1_000_000);
        assert!((anthropic - (2.0 + 0.2 + 2.5)).abs() < 1e-9);
        // OpenAI/Fireworks read at 50%; writes bill at the input rate.
        for provider in ["openai", "fireworks"] {
            let cost = base.cost_for_usage(provider, 0, 0, 1_000_000, 1_000_000);
            assert!((cost - (1.0 + 2.0)).abs() < 1e-9, "{provider}");
        }
        // Every other provider bills both at the input rate.
        let custom = base.cost_for_usage("custom", 0, 0, 1_000_000, 1_000_000);
        assert!((custom - 4.0).abs() < 1e-9);
        // Explicit cache rates win over the defaults, and plain cost is unchanged.
        let explicit = ModelPrice {
            cache_read_per_million: Some(0.5),
            cache_write_per_million: Some(3.0),
            ..base.clone()
        };
        assert!(
            (explicit.cost_for_usage("anthropic", 0, 0, 1_000_000, 1_000_000) - 3.5).abs() < 1e-9
        );
        assert!((base.cost(500_000, 100_000) - 2.0).abs() < 1e-9);
        // The cache fields round-trip and stay absent when unset.
        let plain = serde_json::to_string(&base).unwrap();
        assert!(!plain.contains("cache"), "{plain}");
        let cached = serde_json::to_string(&explicit).unwrap();
        assert!(cached.contains("cacheReadPerMillion"));
        assert_eq!(
            serde_json::from_str::<ModelPrice>(&cached).unwrap(),
            explicit
        );
        assert_eq!(serde_json::from_str::<ModelPrice>(&plain).unwrap(), base);
    }

    #[test]
    fn price_keys_and_slots_scope_custom_endpoints() {
        assert_eq!(price_key("openai", None, "gpt"), "openai:gpt");
        assert_eq!(price_key("custom", None, "m"), "custom:m");
        assert_eq!(price_key("custom", Some("  "), "m"), "custom:m");
        assert_eq!(price_key("custom", Some("ep1"), "m"), "custom:ep1:m");
        assert_eq!(price_key("openai", Some("ep1"), "gpt"), "openai:gpt");
        assert_eq!(provider_slot("custom", Some("ep1")), "custom:ep1");
        assert_eq!(provider_slot("custom", None), "custom");
        assert_eq!(provider_slot("anthropic", Some("ep1")), "anthropic");
        assert_eq!(
            crate::ai::requests::price_key("custom", Some("ep1"), "m"),
            "custom:ep1:m"
        );
        assert_eq!(
            crate::ai::requests::provider_slot("custom", Some("ep1")),
            "custom:ep1"
        );
    }

    #[test]
    fn stored_prices_resolve_user_then_legacy_then_catalog() {
        let runtime = Runtime::new();
        runtime
            .set_catalog_prices(
                "custom",
                Some("ep1"),
                HashMap::from([("custom:ep1:m".into(), priced(9.0, 9.0))]),
            )
            .unwrap();
        // A legacy bare-custom catalog entry, as an older store held it.
        runtime
            .sync_prices(
                HashMap::new(),
                HashMap::from([("custom:m".into(), priced(8.0, 8.0))]),
            )
            .unwrap();
        runtime
            .set_user_price("custom", None, "m", Some(priced(7.0, 7.0)))
            .unwrap();
        // Legacy user entry beats the endpoint-scoped catalog entry.
        let state = runtime.state.lock().unwrap();
        assert_eq!(
            state.resolve_price("custom", Some("ep1"), "m"),
            Some(priced(7.0, 7.0))
        );
        drop(state);
        runtime
            .set_user_price("custom", Some("ep1"), "m", Some(priced(6.0, 6.0)))
            .unwrap();
        let state = runtime.state.lock().unwrap();
        assert_eq!(
            state.resolve_price("custom", Some("ep1"), "m"),
            Some(priced(6.0, 6.0))
        );
        // A bare custom request still finds its own entries.
        assert_eq!(
            state.resolve_price("custom", None, "m"),
            Some(priced(7.0, 7.0))
        );
        assert_eq!(state.resolve_price("openai", None, "missing"), None);
        drop(state);
        // Clearing the user entry falls back to the scoped catalog entry.
        runtime
            .set_user_price("custom", Some("ep1"), "m", None)
            .unwrap();
        runtime.set_user_price("custom", None, "m", None).unwrap();
        let state = runtime.state.lock().unwrap();
        assert_eq!(
            state.resolve_price("custom", Some("ep1"), "m"),
            Some(priced(9.0, 9.0))
        );
        assert_eq!(
            state.resolve_price("custom", None, "m"),
            Some(priced(8.0, 8.0))
        );
        assert!(runtime
            .set_user_price("openai", None, "gpt", Some(priced(-1.0, 1.0)))
            .is_err());
    }

    #[test]
    fn catalog_replacement_is_scoped_to_its_slot_and_stamps_refresh() {
        let runtime = Runtime::new();
        runtime
            .set_catalog_prices(
                "custom",
                Some("ep1"),
                HashMap::from([
                    ("custom:ep1:a".into(), priced(1.0, 1.0)),
                    ("custom:ep1:b".into(), priced(2.0, 2.0)),
                ]),
            )
            .unwrap();
        runtime
            .set_catalog_prices(
                "openai",
                None,
                HashMap::from([("openai:gpt".into(), priced(3.0, 3.0))]),
            )
            .unwrap();
        // Replacing the bare custom slot must not wipe the named endpoint's keys.
        runtime
            .set_catalog_prices(
                "custom",
                None,
                HashMap::from([("custom:bare".into(), priced(4.0, 4.0))]),
            )
            .unwrap();
        let snapshot = runtime.prices_snapshot().unwrap();
        assert_eq!(
            snapshot.catalog_prices.get("custom:ep1:a"),
            Some(&priced(1.0, 1.0))
        );
        assert_eq!(
            snapshot.catalog_prices.get("custom:bare"),
            Some(&priced(4.0, 4.0))
        );
        assert_eq!(
            snapshot.catalog_prices.get("openai:gpt"),
            Some(&priced(3.0, 3.0))
        );
        assert!(snapshot.catalog_refreshed_at.contains_key("custom"));
        assert!(snapshot.catalog_refreshed_at.contains_key("custom:ep1"));
        assert!(snapshot.catalog_refreshed_at.contains_key("openai"));
        // Replacing the named slot drops only its own stale keys.
        runtime
            .set_catalog_prices(
                "custom",
                Some("ep1"),
                HashMap::from([("custom:ep1:a".into(), priced(5.0, 5.0))]),
            )
            .unwrap();
        let snapshot = runtime.prices_snapshot().unwrap();
        assert_eq!(
            snapshot.catalog_prices.get("custom:ep1:a"),
            Some(&priced(5.0, 5.0))
        );
        assert!(!snapshot.catalog_prices.contains_key("custom:ep1:b"));
        assert_eq!(
            snapshot.catalog_prices.get("custom:bare"),
            Some(&priced(4.0, 4.0))
        );
        // An invalid entry rejects the whole replacement.
        assert!(runtime
            .set_catalog_prices(
                "openai",
                None,
                HashMap::from([("openai:x".into(), priced(f64::INFINITY, 1.0))])
            )
            .is_err());
        assert!(!runtime
            .prices_snapshot()
            .unwrap()
            .catalog_prices
            .contains_key("openai:x"));
    }

    #[test]
    fn sync_prices_fills_missing_entries_without_clobbering_native_ones() {
        let runtime = Runtime::new();
        runtime
            .set_user_price("openai", None, "gpt", Some(priced(1.0, 1.0)))
            .unwrap();
        runtime
            .sync_prices(
                HashMap::from([
                    ("openai:gpt".into(), priced(9.0, 9.0)),
                    ("openai:new".into(), priced(2.0, 2.0)),
                    ("openai:bad".into(), priced(-1.0, 1.0)),
                ]),
                HashMap::from([("anthropic:claude".into(), priced(3.0, 3.0))]),
            )
            .unwrap();
        let snapshot = runtime.prices_snapshot().unwrap();
        assert_eq!(
            snapshot.user_prices.get("openai:gpt"),
            Some(&priced(1.0, 1.0))
        );
        assert_eq!(
            snapshot.user_prices.get("openai:new"),
            Some(&priced(2.0, 2.0))
        );
        assert!(!snapshot.user_prices.contains_key("openai:bad"));
        assert_eq!(
            snapshot.catalog_prices.get("anthropic:claude"),
            Some(&priced(3.0, 3.0))
        );
    }

    #[test]
    fn native_prices_survive_persist_and_invalid_stored_prices_fail_closed() {
        let directory = crate::test_util::TempDir::named("ai-requests");
        let path = directory.path().join("requests.json");
        let runtime = Runtime::new();
        runtime.initialize(path.clone()).unwrap();
        runtime
            .set_user_price(
                "custom",
                Some("ep1"),
                "m",
                Some(ModelPrice {
                    cache_read_per_million: Some(0.25),
                    ..priced(2.0, 8.0)
                }),
            )
            .unwrap();
        runtime
            .set_catalog_prices(
                "openai",
                None,
                HashMap::from([("openai:gpt".into(), priced(1.0, 4.0))]),
            )
            .unwrap();
        let json = std::fs::read_to_string(&path).unwrap();
        assert!(json.contains("userPrices"), "{json}");
        assert!(json.contains("catalogPrices"));
        assert!(json.contains("catalogRefreshedAt"));
        let restored = Runtime::new();
        restored.initialize(path.clone()).unwrap();
        let snapshot = restored.prices_snapshot().unwrap();
        assert_eq!(
            snapshot
                .user_prices
                .get("custom:ep1:m")
                .unwrap()
                .cache_read_per_million,
            Some(0.25)
        );
        assert_eq!(
            snapshot.catalog_prices.get("openai:gpt"),
            Some(&priced(1.0, 4.0))
        );
        assert!(snapshot.catalog_refreshed_at.contains_key("openai"));
        // A corrupted price value makes the whole store unreadable, fail-closed.
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["userPrices"]["custom:ep1:m"]["inputPerMillion"] = serde_json::json!(-5.0);
        std::fs::write(&path, value.to_string()).unwrap();
        let corrupt = Runtime::new();
        assert!(corrupt.initialize(path.clone()).is_err());
        assert!(corrupt.snapshot().is_err());
        assert!(corrupt.prices_snapshot().is_err());
    }

    #[tokio::test]
    async fn reserve_resolves_native_price_and_finish_settles_cache_tokens() {
        let runtime = Runtime::new();
        runtime
            .configure(RequestPolicy {
                daily_budget_usd: Some(10.0),
            })
            .unwrap();
        runtime
            .set_catalog_prices(
                "anthropic",
                None,
                HashMap::from([("anthropic:claude".into(), priced(3.0, 15.0))]),
            )
            .unwrap();
        let mut rec = record();
        rec.provider = "anthropic".into();
        rec.model = "claude".into();
        runtime
            .run("brief", None, async {
                let reservation = runtime.reserve(rec, 10, 20)?;
                assert_eq!(reservation.price, Some(priced(3.0, 15.0)));
                reservation.finish_with_cache(
                    "response", 1_000_000, 0, 1_000_000, 1_000_000, None, true, "received",
                )
            })
            .await
            .unwrap();
        // 3.0 input + 0.3 cache-read (10%) + 3.75 cache-write (125%) per 1M each.
        let charged = runtime.snapshot().unwrap().charged_usd;
        assert!((charged - 7.05).abs() < 1e-9, "{charged}");
    }

    #[test]
    fn bare_custom_colon_model_ids_persist_and_price_mutations_fail_closed() {
        let runtime = Runtime::new();
        // Named endpoint stays intact while bare custom model with colon (`llama3:8b`) is stored.
        runtime
            .set_catalog_prices(
                "custom",
                Some("ep1"),
                HashMap::from([("custom:ep1:model".into(), priced(1.0, 2.0))]),
            )
            .unwrap();
        runtime
            .set_catalog_prices(
                "custom",
                None,
                HashMap::from([("custom:llama3:8b".into(), priced(0.5, 1.5))]),
            )
            .unwrap();
        let snapshot = runtime.prices_snapshot().unwrap();
        assert_eq!(
            snapshot.catalog_prices.get("custom:ep1:model"),
            Some(&priced(1.0, 2.0))
        );
        assert_eq!(
            snapshot.catalog_prices.get("custom:llama3:8b"),
            Some(&priced(0.5, 1.5))
        );
        assert_eq!(
            runtime
                .state
                .lock()
                .unwrap()
                .resolve_price("custom", None, "llama3:8b"),
            Some(priced(0.5, 1.5))
        );
        assert!(runtime
            .set_user_price("openai", None, "   ", Some(priced(1.0, 2.0)))
            .is_err());

        // Unavailable runtime refuses all mutations including no-op sync_prices.
        runtime.state.lock().unwrap().unavailable = true;
        assert!(runtime.sync_prices(HashMap::new(), HashMap::new()).is_err());
        assert!(runtime
            .set_user_price("openai", None, "gpt", Some(priced(1.0, 1.0)))
            .is_err());
        assert!(runtime
            .set_catalog_prices("openai", None, HashMap::new())
            .is_err());
    }
}
