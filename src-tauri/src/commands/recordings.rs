//! Meeting Recording commands. Settings here are device-local: they are
//! stored in this device's database only and never enter settings transfer
//! or sync.
//!
//! Recording work can block (starting or stopping a track waits for its
//! capture thread; deleting removes files), so each command runs on the
//! blocking pool.
use tauri::{Emitter, State};

use crate::ai;
use crate::db::recordings::MeetingRecording;
use crate::note_entities::NoteReference;
use crate::recording::capture::{AudioInputDevice, SystemAudioSupport};
use crate::recording::permissions::{self, RecordingPermissions};
#[cfg(target_os = "macos")]
use crate::recording::policy;
use crate::recording::runtime::RecordingTranscript;
use crate::recording::runtime::{RecordingCapabilities, RecordingsUsage};
use crate::recording::settings::{RecordingSettings, TranscriptionModelChoice};
use crate::recording::transcribe::models::TranscriptionModelStatus;
use crate::recording::RecordingStatus;
use crate::{run_database_task, AppError, AppResult, AppState};

#[tauri::command]
pub(crate) async fn recording_settings(state: State<'_, AppState>) -> AppResult<RecordingSettings> {
    let database = state.database.clone();
    run_database_task(move || database.recording_settings()).await
}

/// Saves the settings and shows or hides the tray icon to match.
#[tauri::command]
pub(crate) async fn set_recording_settings(
    settings: RecordingSettings,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.set_settings(settings)).await
}

#[tauri::command]
pub(crate) async fn recording_capabilities(
    state: State<'_, AppState>,
) -> AppResult<RecordingCapabilities> {
    Ok(state.recording.capabilities())
}

#[tauri::command]
pub(crate) async fn recording_input_devices(
    state: State<'_, AppState>,
) -> AppResult<Vec<AudioInputDevice>> {
    let runtime = state.recording.clone();
    run_database_task(move || Ok::<_, String>(runtime.input_devices())).await
}

#[tauri::command]
pub(crate) async fn open_system_audio_settings() -> AppResult<()> {
    #[cfg(target_os = "macos")]
    {
        open::that(policy::SYSTEM_AUDIO_SETTINGS_URL).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn recording_status(state: State<'_, AppState>) -> AppResult<RecordingStatus> {
    Ok(state.recording.status())
}

#[tauri::command]
pub(crate) async fn recording_start(
    event_ref: Option<NoteReference>,
    title: String,
    attendees: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> AppResult<RecordingStatus> {
    let runtime = state.recording.clone();
    let attendees = attendees.unwrap_or_default();
    run_database_task(move || runtime.start_meeting(event_ref, &title, &attendees)).await
}

#[tauri::command]
pub(crate) async fn recording_continue(
    recording_id: String,
    state: State<'_, AppState>,
) -> AppResult<RecordingStatus> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.continue_recording(&recording_id)).await
}

#[tauri::command]
pub(crate) async fn recording_pause(state: State<'_, AppState>) -> AppResult<RecordingStatus> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.pause()).await
}

#[tauri::command]
pub(crate) async fn recording_resume(state: State<'_, AppState>) -> AppResult<RecordingStatus> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.resume()).await
}

#[tauri::command]
pub(crate) async fn recording_stop(state: State<'_, AppState>) -> AppResult<RecordingStatus> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.stop()).await
}

#[tauri::command]
pub(crate) async fn list_recordings(
    event_ref: NoteReference,
    state: State<'_, AppState>,
) -> AppResult<Vec<MeetingRecording>> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.list_recordings(&event_ref)).await
}

#[tauri::command]
pub(crate) async fn delete_recording(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.delete_recording(&id)).await
}

#[tauri::command]
pub(crate) async fn dismiss_recording_review(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.dismiss_recording_review(&id)).await
}

#[tauri::command]
pub(crate) async fn delete_recording_audio(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.delete_recording_audio(&id)).await
}

#[tauri::command]
pub(crate) async fn recordings_usage(state: State<'_, AppState>) -> AppResult<RecordingsUsage> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.usage()).await
}

#[tauri::command]
pub(crate) async fn delete_all_recording_audio(state: State<'_, AppState>) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.delete_all_audio()).await
}

#[tauri::command]
pub(crate) async fn delete_all_recordings(state: State<'_, AppState>) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.delete_all_recordings()).await
}

/// Asks for microphone permission (waiting for the user's answer) and, where
/// system audio is available, makes macOS ask for it now too.
#[tauri::command]
pub(crate) async fn request_recording_permissions(
    state: State<'_, AppState>,
) -> AppResult<RecordingPermissions> {
    let system_audio = state.recording.capabilities().system_audio == SystemAudioSupport::Available;
    run_database_task(move || Ok::<_, String>(permissions::request(system_audio))).await
}

/// The user confirmed quitting during a recording: stop it, then continue
/// the usual exit handshake (`compose-before-exit`, then `finish_exit`).
#[tauri::command]
pub(crate) async fn recording_confirm_quit(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || {
        runtime.stop_if_active();
        Ok::<_, String>(())
    })
    .await?;
    let _ = app.emit("compose-before-exit", ());
    Ok(())
}

#[tauri::command]
pub(crate) async fn transcription_models(
    state: State<'_, AppState>,
) -> AppResult<Vec<TranscriptionModelStatus>> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.transcription_models()).await
}

/// Starts the download in the background and returns.
#[tauri::command]
pub(crate) async fn download_transcription_model(
    model: TranscriptionModelChoice,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.download_transcription_model(model).map(drop)).await
}

#[tauri::command]
pub(crate) async fn cancel_transcription_model_download(
    model: TranscriptionModelChoice,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.cancel_transcription_model_download(model)).await
}

#[tauri::command]
pub(crate) async fn delete_transcription_model(
    model: TranscriptionModelChoice,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.delete_transcription_model(model)).await
}

/// Queues a recording for transcription (Retry).
#[tauri::command]
pub(crate) async fn transcribe_recording(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.transcribe_recording(&id)).await
}

#[tauri::command]
pub(crate) async fn recording_transcript(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<RecordingTranscript> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.recording_transcript(&id)).await
}

#[tauri::command]
pub(crate) async fn suggest_recording_vocabulary(
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::recording::vocabulary::VocabularySuggestion>> {
    let runtime = state.recording.clone();
    run_database_task(move || runtime.suggest_vocabulary()).await
}

#[tauri::command]
pub(crate) async fn cloud_transcribe_recording(
    id: String,
    provider: ai::AiProvider,
    model: String,
    endpoint: Option<String>,
    custom_endpoint_id: Option<String>,
    diarize: bool,
    state: State<'_, AppState>,
) -> AppResult<RecordingTranscript> {
    let api_key = ai::get_key_for(provider, custom_endpoint_id.as_deref())?
        .ok_or_else(|| AppError::from("No AI API key configured"))?;
    let runtime = state.recording.clone();
    run_database_task(move || {
        runtime.cloud_transcribe_recording(
            &id,
            provider,
            &model,
            endpoint.as_deref(),
            diarize,
            &api_key,
        )
    })
    .await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordingReviewContext {
    pub recording: MeetingRecording,
    pub recap: Option<ai::MeetingRecap>,
    pub transcript_bytes: usize,
    pub over_budget: bool,
    pub duration_ms: u64,
    pub has_user_notes: bool,
    pub notes_excluded_from_ai: bool,
}

#[tauri::command]
pub(crate) async fn latest_transcribed_recording(
    state: State<'_, AppState>,
) -> AppResult<Option<MeetingRecording>> {
    let database = state.database.clone();
    run_database_task(move || database.latest_transcribed_recording()).await
}

#[tauri::command]
pub(crate) async fn recording_review_context(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<RecordingReviewContext> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<RecordingReviewContext> {
        let recording = database
            .recording(&id)?
            .ok_or_else(|| AppError::from("This recording no longer exists."))?;
        let recap = database
            .recording_recap_json(&id)?
            .and_then(|json| serde_json::from_str::<ai::MeetingRecap>(&json).ok());
        // Notes are included so has_user_notes / notes_excluded_from_ai come
        // from the same read; the probe still omits them, as before. No
        // Transcribed gate: review context works for any recording.
        let ctx =
            crate::services::recordings::load_recap_context(&database, &recording, None, true)?;
        let raw_bytes: usize = ctx.segments.iter().map(|s| s.text.len()).sum();
        let has_user_notes = ctx.user_notes.is_some();
        let notes_excluded_from_ai = ctx.notes_excluded_from_ai;
        let over_budget = if ctx.segments.is_empty() {
            false
        } else {
            let probe = ai::MeetingRecapRequest {
                provider: ai::AiProvider::OpenAi,
                model: String::new(),
                endpoint: None,
                reasoning: ai::Reasoning::Default,
                title: recording.title.clone(),
                started_at: recording.started_at.clone(),
                duration_ms: recording.duration_ms.max(0) as u64,
                speaker_labels: ctx.speaker_labels,
                attendees: ctx.attendees,
                own_addresses: ctx.own_addresses,
                own_names: ctx.own_names,
                segments: ctx.segments,
                user_notes: None,
                summary_instructions: None,
                range: None,
            };
            ai::meeting_recap::build_recap_payload(&probe).is_err()
        };
        Ok(RecordingReviewContext {
            duration_ms: recording.duration_ms.max(0) as u64,
            recording,
            recap,
            transcript_bytes: raw_bytes,
            over_budget,
            has_user_notes,
            notes_excluded_from_ai,
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn summarize_recording(
    id: String,
    options: Option<crate::services::recordings::RecapOptions>,
    config: super::ai::AiInvocationConfig,
    state: State<'_, AppState>,
) -> AppResult<ai::MeetingRecap> {
    let api_key = config.required_api_key()?;
    let super::ai::AiInvocationConfig {
        provider,
        model,
        endpoint,
        reasoning,
        control,
        ..
    } = config;
    let database = state.database.clone();
    let rec_id = id.clone();
    let options = options.unwrap_or_default();
    let prepared = run_database_task(move || {
        crate::services::recordings::build_meeting_recap_request(
            &database, &rec_id, &options, provider, model, endpoint, reasoning,
        )
    })
    .await?;

    let mut purpose = ai::RequestPurpose::about(
        "meeting_recap",
        &prepared.title,
        Some(prepared.segments.len()),
    );
    purpose.control = control;
    let recap = ai::with_purpose(purpose, ai::summarize_meeting_recap(prepared, &api_key))
        .await
        .map_err(AppError::from)?;

    let database = state.database.clone();
    let recap_to_save = recap.clone();
    let save_id = id.clone();
    run_database_task(move || -> AppResult<()> {
        let json = serde_json::to_string(&recap_to_save).map_err(AppError::message)?;
        database.save_recording_recap(&save_id, &json)?;
        Ok(())
    })
    .await?;
    state.recording.notify_recordings_changed(&id);
    Ok(recap)
}
