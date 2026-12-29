//! Desktop Tauri adapter around [`threestrands_core::runtime_events`].

pub use threestrands_core::runtime_events::*;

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
