//! Tauri-free sink for events the backend emits to the frontend
//! (`docs/core-runtime-headless-auth-design.md`). The desktop app backs
//! it with [`TauriEventSink`]; a headless runtime and tests use
//! [`BroadcastEventSink`], which reports no window and no interactive
//! approvals.

use std::sync::Arc;

/// One emitted event: the Tauri event name plus its JSON payload.
/// Constructed by [`BroadcastEventSink`], which no desktop path uses yet.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeEvent {
    pub event: &'static str,
    pub payload: serde_json::Value,
}

/// Where backend events go. Object-safe so callers hold an
/// `Arc<dyn AppEventSink>` instead of a `tauri::AppHandle`.
pub trait AppEventSink: Send + Sync + 'static {
    fn emit_json(&self, event: &'static str, payload: serde_json::Value);
    /// A live subscription to every later emitted event, for the
    /// headless event stream. Sinks without a broadcast channel (a
    /// test double) return `None` and the stream refuses cleanly.
    fn subscribe(&self) -> Option<tokio::sync::broadcast::Receiver<RuntimeEvent>> {
        None
    }
    fn focus_window(&self) -> bool {
        false
    }
    // Read by the headless approval gating landing after this refactor.
    #[allow(dead_code)]
    fn supports_interactive_approvals(&self) -> bool {
        false
    }
}

/// Serializes `payload` and emits it through `sink`. A serialization
/// failure is logged and dropped, matching the old `let _ = handle.emit(..)`
/// call sites this replaces.
pub(crate) fn emit_event<T: serde::Serialize>(
    sink: &dyn AppEventSink,
    event: &'static str,
    payload: &T,
) {
    match serde_json::to_value(payload) {
        Ok(payload) => sink.emit_json(event, payload),
        Err(error) => {
            log::warn!(target: "runtime_events", "could not serialize {event} event: {error}")
        }
    }
}

/// [`emit_event`] for an optional sink; `None` (tests without a
/// frontend) is a no-op.
pub(crate) fn emit_event_opt<T: serde::Serialize>(
    sink: &Option<Arc<dyn AppEventSink>>,
    event: &'static str,
    payload: &T,
) {
    if let Some(sink) = sink {
        emit_event(sink.as_ref(), event, payload);
    }
}

/// Desktop sink wrapping the Tauri app handle. Every event goes to
/// the webview through the handle and onto an internal broadcast
/// channel, so the headless event stream (`mcp/events`) observes the
/// same events the UI does from the one shared sink.
#[cfg(desktop)]
#[derive(Clone)]
pub struct TauriEventSink {
    handle: tauri::AppHandle,
    sender: tokio::sync::broadcast::Sender<RuntimeEvent>,
}

#[cfg(desktop)]
impl TauriEventSink {
    pub fn new(handle: tauri::AppHandle) -> Self {
        let (sender, _) = tokio::sync::broadcast::channel(256);
        Self { handle, sender }
    }
}

#[cfg(desktop)]
impl AppEventSink for TauriEventSink {
    fn emit_json(&self, event: &'static str, payload: serde_json::Value) {
        use tauri::Emitter;
        let _ = self.handle.emit(event, payload.clone());
        let _ = self.sender.send(RuntimeEvent { event, payload });
    }

    fn subscribe(&self) -> Option<tokio::sync::broadcast::Receiver<RuntimeEvent>> {
        Some(self.sender.subscribe())
    }

    fn focus_window(&self) -> bool {
        use tauri::Manager;
        crate::focus_main_window(&self.handle);
        self.handle.get_webview_window("main").is_some()
    }

    fn supports_interactive_approvals(&self) -> bool {
        true
    }
}

/// Headless sink backed by a Tokio broadcast channel. Emitted events
/// go to whoever subscribed; with no subscriber they are dropped.
/// Constructed by the headless runtime landing after this refactor.
#[allow(dead_code)]
#[derive(Clone)]
pub struct BroadcastEventSink {
    sender: tokio::sync::broadcast::Sender<RuntimeEvent>,
}

#[allow(dead_code)]
const DEFAULT_CAPACITY: usize = 256;

#[allow(dead_code)]
impl BroadcastEventSink {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        let (sender, _) = tokio::sync::broadcast::channel(capacity.max(1));
        Self { sender }
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<RuntimeEvent> {
        self.sender.subscribe()
    }
}

impl Default for BroadcastEventSink {
    fn default() -> Self {
        Self::new()
    }
}

impl AppEventSink for BroadcastEventSink {
    fn emit_json(&self, event: &'static str, payload: serde_json::Value) {
        let _ = self.sender.send(RuntimeEvent { event, payload });
    }

    fn subscribe(&self) -> Option<tokio::sync::broadcast::Receiver<RuntimeEvent>> {
        Some(self.sender.subscribe())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serialize;

    #[test]
    fn broadcast_captures_emitted_events() {
        let sink = BroadcastEventSink::new();
        let mut receiver = sink.subscribe();
        sink.emit_json("mail-changed", serde_json::json!({ "kind": "mail" }));
        assert_eq!(
            receiver.try_recv().unwrap(),
            RuntimeEvent {
                event: "mail-changed",
                payload: serde_json::json!({ "kind": "mail" }),
            }
        );
    }

    #[test]
    fn broadcast_captures_typed_events_via_emit_event() {
        #[derive(Serialize)]
        struct Payload {
            count: i64,
        }

        let sink = BroadcastEventSink::new();
        let mut receiver = sink.subscribe();
        emit_event(&sink, "unread-counts-changed", &Payload { count: 3 });
        assert_eq!(
            receiver.try_recv().unwrap(),
            RuntimeEvent {
                event: "unread-counts-changed",
                payload: serde_json::json!({ "count": 3 }),
            }
        );
    }

    #[test]
    fn broadcast_reports_no_window_and_no_interactive_approvals() {
        let sink = BroadcastEventSink::new();
        assert!(!sink.focus_window());
        assert!(!sink.supports_interactive_approvals());
    }

    #[test]
    fn trait_subscribe_receives_emitted_events() {
        let sink = BroadcastEventSink::new();
        let mut receiver = AppEventSink::subscribe(&sink).expect("broadcast sink subscribes");
        sink.emit_json("snooze-woke", serde_json::json!({ "count": 2 }));
        assert_eq!(
            receiver.try_recv().unwrap(),
            RuntimeEvent {
                event: "snooze-woke",
                payload: serde_json::json!({ "count": 2 }),
            }
        );
    }

    #[test]
    fn broadcast_emit_without_subscribers_does_not_panic() {
        let sink = BroadcastEventSink::default();
        sink.emit_json("dropped", serde_json::Value::Null);
        emit_event_opt(&None, "also-dropped", &serde_json::json!({}));
    }
}
