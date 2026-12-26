//! Records what each successful provider request cost and what it was for,
//! for the AI activity log.

use std::sync::{Arc, RwLock};

use super::provider::{AiProvider, ApiProtocol, ProviderRequest};

/// One provider request that returned a successful response, whether or not
/// its content later proved usable. Tokens are zero when the provider did not
/// report usage; `cost_usd` is set only when the provider reported a price.
#[derive(Debug, Clone)]
pub struct UsageEvent {
    pub provider: AiProvider,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cost_usd: Option<f64>,
    /// What the request was for, when the caller said; see `with_purpose`.
    pub purpose: Option<RequestPurpose>,
}

impl UsageEvent {
    /// Every input token the request paid for, cache reads and writes
    /// included. The activity log shows this total; the daily ledger
    /// stores the parts separately.
    pub fn total_input_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.cache_read_input_tokens)
            .saturating_add(self.cache_creation_input_tokens)
    }
}

/// What a provider request was for, as the AI activity log shows it: a
/// feature id plus, for mail, the subject and how many messages were sent.
/// Never email text.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestPurpose {
    pub feature: &'static str,
    pub subject: Option<String>,
    pub message_count: Option<usize>,
    pub control: Option<super::requests::RequestControl>,
    pub scope: super::manifest::SourceScope,
}

impl RequestPurpose {
    pub fn new(feature: &'static str) -> Self {
        Self {
            feature,
            subject: None,
            message_count: None,
            control: None,
            scope: Default::default(),
        }
    }

    pub fn about(feature: &'static str, subject: &str, message_count: Option<usize>) -> Self {
        Self {
            feature,
            subject: Some(subject.to_string()),
            message_count,
            control: None,
            scope: Default::default(),
        }
    }
}

tokio::task_local! {
    static REQUEST_PURPOSE: RequestPurpose;
    static REQUEST_RECORDER: UsageRecorder;
}

/// Runs `future` with every provider request it makes tagged with `purpose`.
pub async fn with_purpose<T>(
    purpose: RequestPurpose,
    future: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let feature = purpose.feature;
    let control = purpose.control.clone();
    super::requests::RUNTIME
        .run(feature, control, REQUEST_PURPOSE.scope(purpose, future))
        .await
}
pub async fn with_purpose_recorded<T>(
    purpose: RequestPurpose,
    future: impl std::future::Future<Output = Result<T, String>>,
) -> Result<(T, Option<super::requests::RequestRecord>), String> {
    let feature = purpose.feature;
    let control = purpose.control.clone();
    super::requests::RUNTIME
        .run_recorded(
            feature,
            control,
            Box::pin(REQUEST_PURPOSE.scope(purpose, future)),
        )
        .await
}

pub(super) fn scope() -> super::manifest::SourceScope {
    REQUEST_PURPOSE
        .try_with(|purpose| purpose.scope.clone())
        .unwrap_or_default()
}

pub(super) async fn with_recorder<T>(
    recorder: UsageRecorder,
    future: impl std::future::Future<Output = T>,
) -> T {
    REQUEST_RECORDER.scope(recorder, future).await
}

/// Runs `future` with `tap` seeing every provider request it records. Each
/// event is then forwarded to the recorder that applied outside this call (an
/// enclosing task-local one, else the global one), so the activity log and
/// daily usage keep counting these requests.
pub async fn with_usage_tap<T>(
    tap: UsageRecorder,
    future: impl std::future::Future<Output = T>,
) -> T {
    let outer = REQUEST_RECORDER.try_with(Clone::clone).ok();
    let combined: UsageRecorder = Arc::new(move |event| {
        tap(event);
        match &outer {
            Some(recorder) => recorder(event),
            None => {
                let recorder = USAGE_RECORDER.read().ok().and_then(|slot| slot.clone());
                if let Some(recorder) = recorder {
                    recorder(event);
                }
            }
        }
    });
    REQUEST_RECORDER.scope(combined, future).await
}

pub type UsageRecorder = Arc<dyn Fn(&UsageEvent) + Send + Sync>;

static USAGE_RECORDER: RwLock<Option<UsageRecorder>> = RwLock::new(None);

/// Installs the sink that persists provider usage. The app sets this once at
/// startup; until then usage is not recorded.
pub fn set_usage_recorder(recorder: UsageRecorder) {
    if let Ok(mut slot) = USAGE_RECORDER.write() {
        *slot = Some(recorder);
    }
}

pub(super) fn record_usage(request: &ProviderRequest<'_>, body: &str) {
    let parsed = parse_usage(request.provider.descriptor().protocol, body);
    record_event(UsageEvent {
        provider: request.provider,
        model: request.model.to_string(),
        input_tokens: parsed.input_tokens,
        output_tokens: parsed.output_tokens,
        cache_read_input_tokens: parsed.cache_read_input_tokens,
        cache_creation_input_tokens: parsed.cache_creation_input_tokens,
        cost_usd: parsed.cost_usd,
        purpose: REQUEST_PURPOSE.try_with(Clone::clone).ok(),
    });
}

/// Persists a usage event into whichever AI activity recorder is active.
pub fn record_event(event: UsageEvent) {
    let recorder = REQUEST_RECORDER
        .try_with(Clone::clone)
        .ok()
        .or_else(|| USAGE_RECORDER.read().ok().and_then(|slot| slot.clone()));
    if let Some(recorder) = recorder {
        recorder(&event);
    }
}

/// Token counts and a reported cost read from one successful response.
/// `input_tokens` excludes prompt-cache tokens, which are reported
/// separately so each can settle at its own rate.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct ParsedUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cost_usd: Option<f64>,
}

/// Reads token counts, and a reported cost when present, from a successful
/// response body. Missing or malformed fields read as zero without
/// discarding valid sibling fields.
pub(super) fn parse_usage(protocol: ApiProtocol, body: &str) -> ParsedUsage {
    let Ok(envelope) = serde_json::from_str::<serde_json::Value>(body) else {
        return ParsedUsage::default();
    };
    let Some(usage) = envelope.get("usage").and_then(serde_json::Value::as_object) else {
        return ParsedUsage::default();
    };
    let u64_field = |map: &serde_json::Map<String, serde_json::Value>, key: &str| {
        map.get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let cost_field = |map: &serde_json::Map<String, serde_json::Value>| {
        map.get("cost")
            .and_then(serde_json::Value::as_f64)
            .filter(|cost| cost.is_finite() && *cost >= 0.0)
    };
    match protocol {
        ApiProtocol::Anthropic => ParsedUsage {
            input_tokens: u64_field(usage, "input_tokens"),
            output_tokens: u64_field(usage, "output_tokens"),
            cache_read_input_tokens: u64_field(usage, "cache_read_input_tokens"),
            cache_creation_input_tokens: u64_field(usage, "cache_creation_input_tokens"),
            cost_usd: None,
        },
        ApiProtocol::OpenAiCompatible => {
            // `prompt_tokens` counts every input token, cache reads and
            // writes included; split the cache parts back out. Reported
            // details are clamped to the prompt total so a malformed body
            // cannot invent tokens or drop valid top-level usage.
            let prompt = u64_field(usage, "prompt_tokens");
            let details = usage
                .get("prompt_tokens_details")
                .and_then(serde_json::Value::as_object);
            let cache_read = details
                .map(|d| u64_field(d, "cached_tokens"))
                .unwrap_or(0)
                .min(prompt);
            let remaining = prompt - cache_read;
            let cache_write = details
                .map(|d| u64_field(d, "cache_write_tokens"))
                .unwrap_or(0)
                .min(remaining);
            ParsedUsage {
                input_tokens: remaining - cache_write,
                output_tokens: u64_field(usage, "completion_tokens"),
                cache_read_input_tokens: cache_read,
                cache_creation_input_tokens: cache_write,
                cost_usd: cost_field(usage),
            }
        }
        ApiProtocol::Disabled => ParsedUsage::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::brief::parse_action_proposals;
    use crate::ai::provider::{call_provider, AiCall};
    use axum::{routing::post, Json, Router};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[test]
    fn usage_is_read_from_each_protocol_and_tolerates_missing_fields() {
        let plain = |input_tokens, output_tokens| ParsedUsage {
            input_tokens,
            output_tokens,
            ..Default::default()
        };
        assert_eq!(
            parse_usage(
                ApiProtocol::OpenAiCompatible,
                r#"{"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":30}}"#
            ),
            plain(120, 30)
        );
        assert_eq!(
            parse_usage(
                ApiProtocol::OpenAiCompatible,
                r#"{"usage":{"prompt_tokens":5,"completion_tokens":2,"cost":0.0042}}"#
            ),
            ParsedUsage {
                cost_usd: Some(0.0042),
                ..plain(5, 2)
            }
        );
        assert_eq!(
            parse_usage(
                ApiProtocol::OpenAiCompatible,
                r#"{"usage":{"prompt_tokens":5,"cost":-1}}"#
            ),
            plain(5, 0)
        );
        // Anthropic keeps cache tokens beside, not inside, `input_tokens`.
        assert_eq!(
            parse_usage(
                ApiProtocol::Anthropic,
                r#"{"content":[],"usage":{"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":40,"cache_creation_input_tokens":10}}"#
            ),
            ParsedUsage {
                input_tokens: 100,
                output_tokens: 20,
                cache_read_input_tokens: 40,
                cache_creation_input_tokens: 10,
                cost_usd: None,
            }
        );
        assert_eq!(
            parse_usage(ApiProtocol::OpenAiCompatible, r#"{"choices":[]}"#),
            ParsedUsage::default()
        );
        assert_eq!(
            parse_usage(ApiProtocol::OpenAiCompatible, "not json"),
            ParsedUsage::default()
        );
    }

    #[test]
    fn openai_cache_details_are_split_out_of_prompt_tokens_and_clamped() {
        let parsed = parse_usage(
            ApiProtocol::OpenAiCompatible,
            r#"{"usage":{"prompt_tokens":1000,"completion_tokens":50,"prompt_tokens_details":{"cached_tokens":400,"cache_write_tokens":100}}}"#,
        );
        assert_eq!(
            parsed,
            ParsedUsage {
                input_tokens: 500,
                output_tokens: 50,
                cache_read_input_tokens: 400,
                cache_creation_input_tokens: 100,
                cost_usd: None,
            }
        );
        // Details claiming more than the prompt clamp to what was sent.
        let clamped = parse_usage(
            ApiProtocol::OpenAiCompatible,
            r#"{"usage":{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":250,"cache_write_tokens":250}}}"#,
        );
        assert_eq!(
            (
                clamped.input_tokens,
                clamped.cache_read_input_tokens,
                clamped.cache_creation_input_tokens
            ),
            (0, 100, 0)
        );
        // Write tokens clamp to whatever the read tokens left behind.
        let write_clamped = parse_usage(
            ApiProtocol::OpenAiCompatible,
            r#"{"usage":{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":60,"cache_write_tokens":90}}}"#,
        );
        assert_eq!(
            (
                write_clamped.input_tokens,
                write_clamped.cache_read_input_tokens,
                write_clamped.cache_creation_input_tokens
            ),
            (0, 60, 40)
        );
        // Malformed prompt_tokens_details never discards valid prompt/completion/cost.
        for bad_details in [
            r#"[]"#,
            r#""bad""#,
            r#"{"cached_tokens":"100","cache_write_tokens":-1}"#,
        ] {
            let body = format!(
                r#"{{"usage":{{"prompt_tokens":120,"completion_tokens":30,"cost":0.02,"prompt_tokens_details":{bad_details}}}}}"#
            );
            assert_eq!(
                parse_usage(ApiProtocol::OpenAiCompatible, &body),
                ParsedUsage {
                    input_tokens: 120,
                    output_tokens: 30,
                    cache_read_input_tokens: 0,
                    cache_creation_input_tokens: 0,
                    cost_usd: Some(0.02),
                },
                "{bad_details}"
            );
        }
    }

    #[test]
    fn total_input_tokens_sums_cache_parts() {
        let mut event = tap_event("total-test");
        assert_eq!(event.total_input_tokens(), 1);
        event.cache_read_input_tokens = 40;
        event.cache_creation_input_tokens = 10;
        event.input_tokens = 100;
        assert_eq!(event.total_input_tokens(), 150);
        event.input_tokens = u64::MAX;
        assert_eq!(event.total_input_tokens(), u64::MAX);
    }

    /// The global recorder is process-wide; tests that replace it take turns.
    static GLOBAL_RECORDER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn tap_event(model: &str) -> UsageEvent {
        UsageEvent {
            provider: AiProvider::Custom,
            model: model.to_string(),
            input_tokens: 1,
            output_tokens: 2,
            cache_read_input_tokens: 0,
            cache_creation_input_tokens: 0,
            cost_usd: None,
            purpose: None,
        }
    }

    #[tokio::test]
    async fn usage_tap_sees_events_and_forwards_to_the_global_or_enclosing_recorder() {
        let _turn = GLOBAL_RECORDER.lock().await;
        let tapped: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let global: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let outer: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let global_sink = Arc::clone(&global);
        set_usage_recorder(Arc::new(move |event| {
            if event.model.starts_with("tap-test-") {
                global_sink.lock().unwrap().push(event.model.clone());
            }
        }));
        let make_tap = |sink: &Arc<Mutex<Vec<String>>>| -> UsageRecorder {
            let sink = Arc::clone(sink);
            Arc::new(move |event| sink.lock().unwrap().push(event.model.clone()))
        };
        with_usage_tap(make_tap(&tapped), async {
            record_event(tap_event("tap-test-a"));
        })
        .await;
        assert_eq!(*tapped.lock().unwrap(), vec!["tap-test-a"]);
        assert_eq!(*global.lock().unwrap(), vec!["tap-test-a"]);

        // With an enclosing task-local recorder, that one gets the event
        // instead of the global recorder.
        with_recorder(make_tap(&outer), async {
            with_usage_tap(make_tap(&tapped), async {
                record_event(tap_event("tap-test-b"));
            })
            .await;
        })
        .await;
        assert_eq!(*tapped.lock().unwrap(), vec!["tap-test-a", "tap-test-b"]);
        assert_eq!(*outer.lock().unwrap(), vec!["tap-test-b"]);
        assert_eq!(*global.lock().unwrap(), vec!["tap-test-a"]);
    }

    #[tokio::test]
    async fn usage_is_recorded_for_successful_responses_even_when_the_content_is_unusable() {
        async fn respond() -> Json<serde_json::Value> {
            Json(
                json!({"choices":[{"message":{"content":"not json"}}],"usage":{"prompt_tokens":77,"completion_tokens":11}}),
            )
        }
        let _turn = GLOBAL_RECORDER.lock().await;
        let recorded: Arc<Mutex<Vec<UsageEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&recorded);
        // The recorder is process-wide; keep only this test's model.
        set_usage_recorder(Arc::new(move |event| {
            if event.model == "usage-test-model" {
                sink.lock().unwrap().push(event.clone());
            }
        }));
        let app = Router::new().route("/chat/completions", post(respond));
        let (endpoint, server) = crate::test_util::serve(app).await;

        let purpose = RequestPurpose::about("brief", "Lunch", Some(3));
        let content = with_purpose(
            purpose.clone(),
            call_provider(AiCall {
                feature: crate::ai::manifest::Feature::Connection,
                provider: AiProvider::Custom,
                model: "usage-test-model",
                endpoint: Some(&endpoint),
                system_prompt: "system",
                prompt: "prompt",
                max_tokens: 100,
                temperature: 0.1,
                schema: None,
                api_key: "key",
            }),
        )
        .await
        .unwrap();
        assert!(parse_action_proposals(&content, &[]).is_err());
        server.abort();

        let events = recorded.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].provider.id(), "custom");
        assert_eq!(
            (
                events[0].input_tokens,
                events[0].output_tokens,
                events[0].cache_read_input_tokens,
                events[0].cache_creation_input_tokens,
                events[0].cost_usd
            ),
            (77, 11, 0, 0, None)
        );
        // The activity log learns what the request was for, never its text.
        assert_eq!(events[0].purpose, Some(purpose));
    }
}
