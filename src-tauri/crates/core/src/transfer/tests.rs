use super::*;

#[test]
fn drafts_and_their_server_links_never_enter_the_settings_export() {
    let db = Database::open_memory();
    db.adopt_account("you@example.com").unwrap();
    let mut draft = db
        .create_draft("new", None, "you@example.com", &[])
        .unwrap();
    draft.subject = "Private draft subject".into();
    draft.body = "Private draft body".into();
    db.save_draft(draft).unwrap();
    let exported =
        serde_json::to_string(&build_export_payload(&db, payload().preferences).unwrap()).unwrap();
    assert!(!exported.contains("Private draft"));
    assert!(!exported.contains("draft_server") && !exported.contains("serverDraft"));
}

#[cfg(desktop)]
#[test]
fn mcp_tokens_never_enter_the_settings_export() {
    use sha2::{Digest, Sha256};

    let db = Database::open_memory();
    let created = db
        .create_mcp_token(
            "Export sentinel label z7k3",
            crate::db::mcp::McpAccessLevel::ReadOnly,
            None,
        )
        .unwrap();
    let token_hash = hex::encode(Sha256::digest(created.raw_token.as_bytes()));
    let exported =
        serde_json::to_string(&build_export_payload(&db, payload().preferences).unwrap()).unwrap();
    assert!(!exported.contains("Export sentinel label z7k3"));
    assert!(!exported.contains(&created.raw_token));
    assert!(!exported.contains(&token_hash));
    assert!(!exported.contains(&created.token.id));
    assert!(!exported.contains("mcp_token") && !exported.contains("mcpToken"));
}

#[cfg(desktop)]
#[test]
fn mcp_proposals_never_enter_the_settings_export() {
    let db = Database::open_memory();
    let proposal = db
        .create_mcp_proposal(&crate::db::mcp_proposals::NewMcpProposal {
            kind: crate::db::mcp_proposals::McpProposalKind::SendDraft,
            account_id: "you@example.com".into(),
            client_name: "Export sentinel client".into(),
            client_version: "1.0".into(),
            token_id: None,
            token_label: None,
            title: "Export sentinel title z7k3".into(),
            summary: "Export sentinel summary".into(),
            reason: Some("Export sentinel reason".into()),
            payload_json: serde_json::json!({ "draftId": "sentinel-draft" }),
        })
        .unwrap();
    let exported =
        serde_json::to_string(&build_export_payload(&db, payload().preferences).unwrap()).unwrap();
    assert!(!exported.contains("Export sentinel"));
    assert!(!exported.contains(&proposal.id));
    assert!(!exported.contains("mcp_proposal") && !exported.contains("mcpProposal"));
}

#[test]
fn export_size_validation_matches_the_import_limit() {
    assert!(validate_export_size(0).is_ok());
    assert!(validate_export_size(MAX_FILE_BYTES).is_ok());
    assert!(validate_export_size(MAX_FILE_BYTES + 1).is_err());
}

#[test]
fn recording_settings_and_recordings_stay_on_the_device() {
    use crate::recording::settings::{KeepAudio, RecordingSettings, TranscriptionModelChoice};
    let database = Database::open_memory();
    let export = |database: &Database| {
        let mut json =
            serde_json::to_value(build_export_payload(database, payload().preferences).unwrap())
                .unwrap();
        json.as_object_mut().unwrap().remove("exportedAt");
        json.to_string()
    };
    let before = export(&database);
    database
        .set_recording_settings(&RecordingSettings {
            record_meetings: true,
            microphone_device_uid: Some("custom-mic-uid".into()),
            transcription_engine: crate::recording::settings::TranscriptionEngineChoice::Whisper,
            transcription_model: TranscriptionModelChoice::Accurate,
            transcription_language: Some("es".into()),
            transcribe_during_meetings: false,
            keep_audio: KeepAudio::UntilDeleted,
            offer_to_record: false,
            show_upcoming_meetings_in_tray: false,
            tray_next_meeting_title: crate::recording::settings::TrayNextMeetingTitle::TimeOnly,
            remind_to_tell: false,
            summarize_with_ai: true,
            include_my_notes: true,
            attach_transcript: true,
            consent_acknowledged: true,
            custom_vocabulary: vec!["ThreeStrands".into()],
            cloud_transcription_enabled: true,
            cloud_transcription_disclosure_acknowledged: true,
            cloud_transcription_default: true,
            cloud_transcription_provider: Some(crate::ai::AiProvider::OpenRouter),
            cloud_transcription_model: "microsoft/mai-transcribe-2".into(),
            cloud_transcription_endpoint: Some("https://custom.example/v1".into()),
            cloud_transcription_custom_endpoint_id: Some("custom-1".into()),
            cloud_transcription_diarize: true,
        })
        .unwrap();
    let after = export(&database);
    assert_eq!(before, after, "recording settings changed the export");
    // Every field, so a new one is covered as soon as it exists.
    let fields = serde_json::to_value(RecordingSettings::default()).unwrap();
    let keys: Vec<&String> = fields.as_object().unwrap().keys().collect();
    assert!(keys.iter().any(|key| *key == "transcribeDuringMeetings"));
    assert!(keys.iter().any(|key| *key == "transcriptionEngine"));
    assert!(keys.iter().any(|key| *key == "cloudTranscriptionEnabled"));
    assert!(keys.iter().any(|key| *key == "showUpcomingMeetingsInTray"));
    assert!(keys.iter().any(|key| *key == "trayNextMeetingTitle"));
    assert!(keys
        .iter()
        .any(|key| *key == "cloudTranscriptionCustomEndpointId"));
    assert_eq!(keys.len(), 24);
    for key in keys {
        assert!(!after.contains(key.as_str()), "{key}");
    }
}

#[test]
fn custom_ai_endpoints_round_trip_and_omit_when_empty() {
    let default_json = serde_json::to_value(&payload().preferences).unwrap();
    assert!(default_json.get("aiCustomEndpoints").is_none());
    assert!(default_json.get("aiCustomEndpointId").is_none());

    let mut with_custom = payload();
    with_custom.preferences.ai_provider = AiProvider::Custom;
    with_custom.preferences.ai_endpoint = "https://gw.example/v1".into();
    with_custom.preferences.ai_custom_endpoint_id = Some("corp-gw".into());
    with_custom.preferences.ai_custom_endpoints = vec![
        TransferAiCustomEndpoint {
            id: "corp-gw".into(),
            name: "Corp Gateway".into(),
            endpoint: "https://gw.example/v1".into(),
        },
        TransferAiCustomEndpoint {
            id: "local-ollama".into(),
            name: "Local Ollama".into(),
            endpoint: "http://localhost:11434/v1".into(),
        },
    ];
    let encoded = encrypt(&with_custom, "correct horse").unwrap();
    let decoded = decrypt(&encoded, "correct horse").unwrap();
    assert_eq!(
        decoded.preferences.ai_custom_endpoints,
        with_custom.preferences.ai_custom_endpoints
    );
    assert_eq!(
        decoded.preferences.ai_custom_endpoint_id.as_deref(),
        Some("corp-gw")
    );
}

#[test]
fn settings_exports_exclude_notes() {
    let database = Database::open_memory();
    database
        .create_note("Private plans", "secret-note-body [[Someone]]")
        .unwrap();
    database
        .save_daily_note("2031-04-05", "secret-daily-body")
        .unwrap();
    let json =
        serde_json::to_string(&build_export_payload(&database, payload().preferences).unwrap())
            .unwrap();
    for private in [
        "Private plans",
        "secret-note-body",
        "secret-daily-body",
        "2031-04-05",
    ] {
        assert!(!json.contains(private), "{private}");
    }
}

#[test]
fn settings_exports_exclude_system_contact_cache_and_connection_settings() {
    let database = Database::open_memory();
    let connection = crate::system_contacts::ContactConnection {
        selected_sources: vec!["private-source-id".into()],
        ..Default::default()
    };
    let contact = crate::system_contacts::SystemContact {
        id: "private-native-id".into(),
        source_id: "private-source-id".into(),
        addresses: vec!["private-system-contact@example.org".into()],
        ..Default::default()
    };
    database
        .replace_system_contacts(&connection, &[contact])
        .unwrap();
    let exported = build_export_payload(&database, payload().preferences).unwrap();
    assert!(exported.contacts.is_empty());
    let json = serde_json::to_string(&exported).unwrap();
    assert!(!json.contains("private-system-contact"));
    assert!(!json.contains("private-source-id"));
    assert!(!json.contains("private-native-id"));
}

fn payload() -> TransferPayload {
    TransferPayload {
        signatures: None,
        version: VERSION,
        exported_at: "2026-03-06T00:00:00Z".to_string(),
        preferences: TransferPreferences {
            theme: "dark".to_string(),
            accent: "rose".to_string(),
            font_scale: 110,
            font_family: "system".to_string(),
            email_minimum_font_size: 18,
            email_zoom: default_email_zoom(),
            email_text_colors: default_email_text_colors(),
            mark_read_on_archive: false,
            mark_read_on_open: true,
            mark_read_on_trash: false,
            show_total_inbox_count: false,
            mark_read_on_snooze: false,
            snooze_returns_unread: false,
            after_triage: default_after_triage(),
            auto_read_delay_seconds: 2,
            show_starred_inbox: true,
            load_remote_images: false,
            selected_account_id: Some("person@example.com".to_string()),
            ai_provider: AiProvider::None,
            ai_model: String::new(),
            ai_fast_model: String::new(),
            ai_endpoint: String::new(),
            ai_custom_endpoints: Vec::new(),
            ai_custom_endpoint_id: None,
            ai_features: AiFeaturePreferences {
                draft_assist: false,
                summarize: false,
                action_extraction: false,
                contact_enrichment: false,
                classify: false,
                proactive_briefs: false,
                proactive_known_senders_only: false,
                thread_chat: false,
                meeting_assistance: false,
                commitment_verification: false,
            },
            availability_preferences: default_availability_preferences(),
            calendar_colors: CalendarColors::new(),
            writing_profiles: WritingProfiles::new(),
            meeting_summary_instructions: String::new(),
            availability_profiles: AvailabilityProfiles::default(),
        },
        accounts: vec![TransferAccount {
            email: "person@example.com".to_string(),
            nickname: None,
            display_name: Some("Person".to_string()),
            color: "#4285F4".to_string(),
            provider: "gmail".to_string(),
            sort_order: 0,
            imap: None,
            imap_label_bindings: Vec::new(),
            gmail_imap_converted: false,
        }],
        split_inboxes: vec![],
        snippets: vec![],
        contacts: vec![],
        retention_days: Some(90),
        contact_groups: None,
        sender_rules: None,
        blocked_senders: None,
        calendar_accounts: Vec::new(),
        signing_preferences: None,
    }
}

#[test]
fn a_staged_import_lists_accounts_without_writing_and_applies_the_choice() {
    let database = Database::open_memory();
    database.adopt_account("work@example.com").unwrap();
    let mut candidate = payload();
    candidate.accounts.push(TransferAccount {
        email: "work@example.com".to_string(),
        nickname: Some("Work".to_string()),
        display_name: None,
        color: "#123456".to_string(),
        provider: "gmail".to_string(),
        sort_order: 1,
        imap: None,
        imap_label_bindings: Vec::new(),
        gmail_imap_converted: false,
    });
    candidate.accounts[0].provider = "imap".to_string();
    let staged = StagedImport::default();

    let preview = stage_import(&database, &staged, candidate).unwrap();
    let listed: Vec<_> = preview
        .accounts
        .iter()
        .map(|account| (account.email.as_str(), account.set_up_here))
        .collect();
    assert_eq!(
        listed,
        [("person@example.com", false), ("work@example.com", true)]
    );
    assert!(
        database
            .get_account("person@example.com")
            .unwrap()
            .is_none(),
        "previewing writes nothing"
    );

    apply_staged_import(&database, &staged, &["Person@Example.com".to_string()]).unwrap();
    let person = database.get_account("person@example.com").unwrap().unwrap();
    assert!(
        !person.on_this_device,
        "an unchosen account is available, not waiting to reconnect"
    );
    assert_eq!(
        database
            .get_account("work@example.com")
            .unwrap()
            .unwrap()
            .nickname
            .as_deref(),
        Some("Work")
    );

    let error = apply_staged_import(&database, &staged, &[]).unwrap_err();
    assert!(
        error.contains("Choose a settings file"),
        "a staged import applies once"
    );
}

#[test]
fn staging_rejects_an_invalid_import_and_cancel_discards_it() {
    let database = Database::open_memory();
    let staged = StagedImport::default();
    let mut invalid = payload();
    invalid.accounts[0].provider = "carrier-pigeon".to_string();
    assert!(stage_import(&database, &staged, invalid).is_err());
    assert!(apply_staged_import(&database, &staged, &[]).is_err());

    stage_import(&database, &staged, payload()).unwrap();
    cancel_staged_import(&staged).unwrap();
    assert!(apply_staged_import(&database, &staged, &[]).is_err());
    assert!(database.list_accounts().unwrap().is_empty());
}

#[test]
fn encrypted_transfer_round_trips_without_plaintext_account_data() {
    let encoded = encrypt(&payload(), "correct horse").unwrap();
    let serialized = String::from_utf8(encoded.clone()).unwrap();
    assert!(!serialized.contains("person@example.com"));
    let decoded = decrypt(&encoded, "correct horse").unwrap();
    assert_eq!(decoded.accounts[0].email, "person@example.com");
    assert_eq!(decoded.preferences.theme, "dark");
}

#[test]
fn current_envelope_uses_v5() {
    let encoded = encrypt(&payload(), "correct horse").unwrap();
    let envelope: EncryptedEnvelope = serde_json::from_slice(&encoded).unwrap();

    assert_eq!(envelope.format, "threestrands-settings");
    assert_eq!(envelope.version, 5);
    assert_eq!(envelope.version, VERSION);
    assert_eq!(
        decrypt(&encoded, "correct horse").unwrap().accounts[0].email,
        "person@example.com"
    );
}

#[test]
fn v1_payload_defaults_availability_preferences() {
    let mut serialized = serde_json::to_value(payload()).unwrap();
    serialized["version"] = serde_json::json!(1);
    serialized["preferences"]
        .as_object_mut()
        .unwrap()
        .remove("availabilityPreferences");
    serialized["preferences"]["aiFeatures"]
        .as_object_mut()
        .unwrap()
        .remove("actionExtraction");
    let decoded: TransferPayload = serde_json::from_value(serialized).unwrap();
    assert_eq!(decoded.version, 1);
    assert_eq!(
        decoded
            .preferences
            .availability_preferences
            .default_duration_minutes,
        30
    );
    assert!(!decoded.preferences.ai_features.action_extraction);
    decoded.validate().unwrap();
}

#[test]
fn version_two_export_imports_with_empty_contacts_and_disabled_contact_ai() {
    let mut legacy = serde_json::to_value(payload()).unwrap();
    legacy["version"] = serde_json::json!(2);
    legacy.as_object_mut().unwrap().remove("contacts");
    legacy["preferences"]["aiFeatures"]
        .as_object_mut()
        .unwrap()
        .remove("contactEnrichment");
    let decoded: TransferPayload = serde_json::from_value(legacy).unwrap();
    decoded.validate().unwrap();
    assert!(decoded.contacts.is_empty());
    assert!(!decoded.preferences.ai_features.contact_enrichment);
}

#[test]
fn an_export_from_before_proactive_suggestions_imports_with_them_off() {
    let mut legacy = serde_json::to_value(payload()).unwrap();
    let features = legacy["preferences"]["aiFeatures"].as_object_mut().unwrap();
    features.remove("proactiveBriefs");
    features.remove("proactiveKnownSendersOnly");
    features.insert("summarize".into(), serde_json::json!(true));
    let decoded: TransferPayload = serde_json::from_value(legacy).unwrap();
    decoded.validate().unwrap();
    assert!(decoded.preferences.ai_features.summarize);
    assert!(!decoded.preferences.ai_features.proactive_briefs);
    assert!(!decoded.preferences.ai_features.proactive_known_senders_only);
}

#[test]
fn an_export_from_before_thread_chat_imports_with_it_off() {
    let mut legacy = serde_json::to_value(payload()).unwrap();
    legacy["preferences"]["aiFeatures"]
        .as_object_mut()
        .unwrap()
        .remove("threadChat");
    legacy["preferences"]["aiFeatures"]["proactiveBriefs"] = serde_json::json!(true);
    let decoded: TransferPayload = serde_json::from_value(legacy).unwrap();
    decoded.validate().unwrap();
    assert!(decoded.preferences.ai_features.proactive_briefs);
    assert!(!decoded.preferences.ai_features.thread_chat);

    let mut current = payload();
    current.preferences.ai_features.thread_chat = true;
    let round_trip = decrypt(
        &encrypt(&current, "correct horse").unwrap(),
        "correct horse",
    )
    .unwrap();
    assert!(round_trip.preferences.ai_features.thread_chat);
}

#[test]
fn an_export_from_before_meeting_assistance_imports_with_it_off() {
    let mut legacy = serde_json::to_value(payload()).unwrap();
    legacy["preferences"]["aiFeatures"]
        .as_object_mut()
        .unwrap()
        .remove("meetingAssistance");
    let decoded: TransferPayload = serde_json::from_value(legacy).unwrap();
    decoded.validate().unwrap();
    assert!(!decoded.preferences.ai_features.meeting_assistance);

    let mut current = payload();
    current.preferences.ai_features.meeting_assistance = true;
    let round_trip = decrypt(
        &encrypt(&current, "correct horse").unwrap(),
        "correct horse",
    )
    .unwrap();
    assert!(round_trip.preferences.ai_features.meeting_assistance);
}

#[test]
fn an_export_from_before_commitment_verification_imports_with_it_off() {
    let mut legacy = serde_json::to_value(payload()).unwrap();
    legacy["preferences"]["aiFeatures"]
        .as_object_mut()
        .unwrap()
        .remove("commitmentVerification");
    let decoded: TransferPayload = serde_json::from_value(legacy).unwrap();
    decoded.validate().unwrap();
    assert!(!decoded.preferences.ai_features.commitment_verification);

    let mut current = payload();
    current.preferences.ai_features.commitment_verification = true;
    let round_trip = decrypt(
        &encrypt(&current, "correct horse").unwrap(),
        "correct horse",
    )
    .unwrap();
    assert!(round_trip.preferences.ai_features.commitment_verification);
}

#[test]
fn proactive_suggestion_preferences_round_trip_through_an_encrypted_export() {
    let mut current = payload();
    current.preferences.ai_features.proactive_briefs = true;
    current.preferences.ai_features.proactive_known_senders_only = true;
    let decoded = decrypt(
        &encrypt(&current, "correct horse").unwrap(),
        "correct horse",
    )
    .unwrap();
    assert!(decoded.preferences.ai_features.proactive_briefs);
    assert!(decoded.preferences.ai_features.proactive_known_senders_only);
}

#[test]
fn straitly_provider_round_trips_and_preceding_providers_still_import() {
    let mut current = payload();
    current.preferences.ai_provider = AiProvider::Straitly;
    let decoded = decrypt(
        &encrypt(&current, "correct horse").unwrap(),
        "correct horse",
    )
    .unwrap();
    assert!(matches!(
        decoded.preferences.ai_provider,
        AiProvider::Straitly
    ));
    // Every provider the preceding schema could export keeps importing.
    for id in [
        "none",
        "openai",
        "anthropic",
        "openrouter",
        "fireworks",
        "custom",
    ] {
        let mut object = serde_json::to_value(&payload().preferences)
            .unwrap()
            .as_object()
            .unwrap()
            .clone();
        object.insert("aiProvider".into(), serde_json::Value::String(id.into()));
        let preferences: TransferPreferences = serde_json::from_value(object.into()).unwrap();
        assert_eq!(preferences.ai_provider.id(), id);
    }
}

#[test]
fn several_working_windows_per_day_round_trip_through_an_encrypted_export() {
    let mut current = payload();
    let window = |weekday, start: &str, end: &str| crate::models::AvailabilityWindow {
        weekday,
        start: start.to_string(),
        end: end.to_string(),
    };
    // Every weekday split around lunch, plus a short Saturday: more
    // windows than the previous limit of fourteen allowed.
    current.preferences.availability_preferences.working_windows = (1..=5)
        .flat_map(|weekday| {
            [
                window(weekday, "09:00", "12:00"),
                window(weekday, "13:00", "17:00"),
                window(weekday, "19:00", "20:00"),
            ]
        })
        .chain([window(6, "10:00", "11:00")])
        .collect();
    let decoded = decrypt(
        &encrypt(&current, "correct horse").unwrap(),
        "correct horse",
    )
    .unwrap();
    decoded.validate().unwrap();
    let windows: Vec<(u8, String, String)> = decoded
        .preferences
        .availability_preferences
        .working_windows
        .into_iter()
        .map(|w| (w.weekday, w.start, w.end))
        .collect();
    assert_eq!(windows.len(), 16);
    assert_eq!(
        &windows[..3],
        &[
            (1, "09:00".to_string(), "12:00".to_string()),
            (1, "13:00".to_string(), "17:00".to_string()),
            (1, "19:00".to_string(), "20:00".to_string()),
        ]
    );
}

#[test]
fn an_export_from_before_the_accent_field_existed_defaults_to_purple() {
    let mut serialized = serde_json::to_value(payload()).unwrap();
    serialized["preferences"]
        .as_object_mut()
        .unwrap()
        .remove("accent");
    let decoded: TransferPayload = serde_json::from_value(serialized).unwrap();
    assert_eq!(decoded.preferences.accent, "purple");
    decoded.validate().unwrap();
}

#[test]
fn preferences_reject_unknown_accent_color() {
    let mut candidate = payload();
    candidate.preferences.accent = "neon".to_string();
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains an invalid accent color"
    );
}

#[test]
fn incorrect_password_cannot_decrypt_transfer() {
    let encoded = encrypt(&payload(), "correct horse").unwrap();
    let error = decrypt(&encoded, "wrong password").unwrap_err();
    assert!(error.contains("password is incorrect"));
}

#[test]
fn preferences_reject_unknown_provider() {
    let serialized = serde_json::to_value(&payload().preferences).unwrap();
    let mut object = serialized.as_object().unwrap().clone();
    object.insert(
        "aiProvider".to_string(),
        serde_json::Value::String("secret-provider".to_string()),
    );
    assert!(serde_json::from_value::<TransferPreferences>(object.into()).is_err());
}

#[test]
fn decrypt_accepts_legacy_ai_classify_flag() {
    // The original version 1 exporter required and emitted `classify`;
    // the frozen fixture carries it set to true.
    let decoded = decrypt(fixtures::V1_INITIAL, fixtures::PASSWORD).unwrap();
    assert!(decoded.preferences.ai_features.classify);

    // Still emitted, so a re-export keeps the flag for older builds.
    let round_trip = decrypt(
        &encrypt(&decoded, "correct horse").unwrap(),
        "correct horse",
    )
    .unwrap();
    assert!(round_trip.preferences.ai_features.classify);
}

#[test]
fn transfer_retention_uses_the_native_retention_policy() {
    for retention_days in [None, Some(30), Some(90), Some(365)] {
        let mut candidate = payload();
        candidate.retention_days = retention_days;
        candidate.validate().unwrap();
    }

    for retention_days in [Some(-1), Some(0), Some(31), Some(366)] {
        let mut candidate = payload();
        candidate.retention_days = retention_days;
        assert_eq!(
            candidate.validate().unwrap_err(),
            "The transfer contains an invalid retention period"
        );
    }
}

#[test]
fn an_export_from_before_the_provider_field_existed_defaults_to_gmail() {
    let mut serialized = serde_json::to_value(payload()).unwrap();
    serialized["accounts"] = serde_json::json!([{
        "email": "person@example.com",
        "displayName": "Person",
        "color": "#4285F4",
        "sortOrder": 0
    }]);
    let decoded: TransferPayload = serde_json::from_value(serialized).unwrap();
    assert_eq!(decoded.accounts[0].provider, "gmail");
    decoded.validate().unwrap();
}

#[test]
fn validate_rejects_an_unrecognized_account_provider() {
    let mut candidate = payload();
    candidate.accounts[0].provider = "exchange".to_string();
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains an unrecognized account provider"
    );
}

#[test]
fn an_imap_account_provider_is_now_accepted_on_import() {
    // Phase 1 slice 2 added MailProviderKind::Imap, so a transfer that
    // carries `provider: "imap"` — which earlier builds rejected — now
    // imports. The format version bump to 4 is how an older build knows
    // to refuse an export it cannot represent.
    let mut candidate = payload();
    candidate.accounts[0].provider = "imap".to_string();
    candidate.validate().unwrap();
}

// Phase 2 Slice 5a INTENTIONALLY changes the previous contract that an
// imported IMAP account stays out of the runtime registry: IMAP now has a
// real `MailProvider`, so a catalogued IMAP account enters the registry
// and syncs. An account imported without its password is still marked
// `needs_reauth` (the password lives only in the keychain and never
// travels in a transfer export), and the sync engine's `needs_reauth`
// guard keeps it from syncing until the user re-enters the password — so
// entering the registry is safe. This test now pins THAT contract.
#[cfg(desktop)]
#[test]
fn an_imported_imap_account_enters_the_registry_but_stays_needs_reauth() {
    let path = crate::db::test_support::TempDbPath::new();
    let mut candidate = payload();
    candidate.accounts[0].provider = "imap".to_string();
    let encoded = encrypt(&candidate, "correct horse").unwrap();
    {
        let database = Database::open(&path.path).unwrap();
        apply_import(&database, decrypt(&encoded, "correct horse").unwrap()).unwrap();
    }

    let database = Database::open(&path.path).unwrap();
    let account = database.get_account("person@example.com").unwrap().unwrap();
    assert_eq!(account.provider, "imap");
    // The password did not travel in the export, so the account must be
    // flagged for reauthentication.
    assert_eq!(account.status, "needs_reauth");
    // The new contract: the IMAP account now DOES enter the startup
    // registry (it is no longer skipped), so it can sync once the password
    // is restored. The engine's needs_reauth guard keeps it idle until then.
    let credentials = crate::startup_account_credentials(
        &database,
        &crate::auth::AuthConfig::google_for_test(),
        false,
    );
    let keys: Vec<_> = credentials.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["person@example.com"]);
    assert_eq!(
        credentials[0].1.mail_provider(),
        crate::models::MailProviderKind::Imap
    );
}

#[cfg(desktop)]
#[test]
fn microsoft_oauth_imap_account_round_trips_without_secrets_or_device_local_clients() {
    const CLIENT_ID_SENTINEL: &str = "device-only-entra-client-id-sentinel";
    const DISPLAY_SENTINEL: &str = "Device Only Org Sentinel";
    let email = "outlook.user@example.com";

    // The source device: a Microsoft OAuth IMAP account whose Entra client
    // registration and per-account client binding are device-local.
    let source = Database::open_memory();
    source
        .adopt_mail_account(email, crate::models::MailProviderKind::Imap)
        .unwrap();
    source
        .save_imap_account_settings(
            email,
            &crate::provider::imap::ImapAccountSettings {
                imap_username: email.into(),
                auth_method: crate::provider::imap::ImapAuthMethod::MicrosoftOAuth,
                ..crate::test_util::fixtures::imap_settings()
            },
        )
        .unwrap();
    source
        .upsert_microsoft_oauth_client(
            CLIENT_ID_SENTINEL,
            "contoso.onmicrosoft.com",
            DISPLAY_SENTINEL,
        )
        .unwrap();
    source
        .set_account_oauth_client(email, Some(CLIENT_ID_SENTINEL))
        .unwrap();

    let payload = build_export_payload(&source, payload().preferences).unwrap();
    let exported_account = payload
        .accounts
        .iter()
        .find(|account| account.email == email)
        .expect("the IMAP account is exported");
    assert_eq!(
        exported_account.imap.as_ref().unwrap().auth_method,
        crate::provider::imap::ImapAuthMethod::MicrosoftOAuth
    );
    let exported = serde_json::to_string(&payload).unwrap();
    assert!(exported.contains("\"authMethod\":\"microsoft_oauth\""));
    // Zero device-local or secret material: no client registration, no
    // per-account client binding, and no token of either name.
    assert!(!exported.contains(CLIENT_ID_SENTINEL), "{exported}");
    assert!(!exported.contains(DISPLAY_SENTINEL), "{exported}");
    assert!(!exported.contains("oauthClientId"), "{exported}");
    assert!(!exported.contains("microsoftOAuthClients"), "{exported}");
    assert!(!exported.contains("access_token"), "{exported}");
    assert!(!exported.contains("refresh_token"), "{exported}");
    assert!(!exported.contains("accessToken"), "{exported}");

    // The encrypted bundle imports on a fresh device with the auth method
    // intact, needs_reauth set, and no device-local client state.
    let encoded = encrypt(&payload, "correct horse").unwrap();
    let path = crate::db::test_support::TempDbPath::new();
    {
        let database = Database::open(&path.path).unwrap();
        apply_import(&database, decrypt(&encoded, "correct horse").unwrap()).unwrap();
    }
    let database = Database::open(&path.path).unwrap();
    let settings = database
        .imap_account_settings(email)
        .unwrap()
        .expect("IMAP settings imported");
    assert_eq!(
        settings.auth_method,
        crate::provider::imap::ImapAuthMethod::MicrosoftOAuth
    );
    let account = database.get_account(email).unwrap().unwrap();
    assert_eq!(account.status, "needs_reauth");
    assert_eq!(database.account_oauth_client_id(email).unwrap(), None);
    assert!(database.list_microsoft_oauth_clients().unwrap().is_empty());
}

#[test]
fn legacy_split_inbox_without_account_is_assigned_to_first_account() {
    let mut serialized = serde_json::to_value(payload()).unwrap();
    serialized["splitInboxes"] = serde_json::json!([{
        "id": "legacy-rule",
        "name": "Legacy rule",
        "matchKind": "domain",
        "matchValue": "example.com",
        "sortOrder": 0,
        "createdAt": "2026-03-06T00:00:00Z"
    }]);
    let mut decoded: TransferPayload = serde_json::from_value(serialized).unwrap();

    decoded.migrate_legacy_fields();
    decoded.validate().unwrap();

    assert_eq!(decoded.split_inboxes[0].account_id, "person@example.com");
}

#[test]
fn signatures_and_defaults_round_trip_and_the_preceding_export_preserves_them() {
    use crate::signatures::tests::{defaults, template};
    let db = Database::open_memory();
    let mut signature = template("portable");
    signature.html = "<p>portable<img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j1ioAAAAASUVORK5CYII=\" alt=\"Logo\"></p>".into();
    signature.html.push_str("<img src=\"https://images.example/large-logo.png?version=2&amp;size=large\" alt=\"Hosted logo\">");
    db.store_signature(&signature).unwrap();
    db.store_signature_defaults(&defaults(
        "me@example.com",
        "alias@example.com",
        Some("portable"),
        None,
    ))
    .unwrap();
    let exported = build_export_payload(&db, payload().preferences).unwrap();
    let encoded = encrypt(&exported, fixtures::PASSWORD).unwrap();
    let destination = Database::open_memory();
    apply_import(&destination, decrypt(&encoded, fixtures::PASSWORD).unwrap()).unwrap();
    assert_eq!(
        destination.signature_library().unwrap().signatures[0].text,
        "portable"
    );
    assert_eq!(
        destination.signature_library().unwrap().signatures[0].html,
        signature.html
    );
    assert_eq!(
        destination.signature_library().unwrap().defaults[0].address,
        "alias@example.com"
    );
    let previous = decrypt(fixtures::V5_0_132, fixtures::PASSWORD).unwrap();
    assert!(previous.signatures.is_none());
    apply_import(&destination, previous).unwrap();
    assert_eq!(
        destination.signature_library().unwrap().signatures[0].text,
        "portable"
    );
    assert_eq!(
        destination.signature_library().unwrap().signatures[0].html,
        signature.html
    );
    assert_eq!(
        destination.signature_library().unwrap().defaults[0]
            .new_signature_id
            .as_deref(),
        Some("portable")
    );
    let mut clear = payload();
    clear.signatures = Some(crate::signatures::SignatureLibrary {
        signatures: vec![],
        defaults: vec![],
    });
    apply_import(&destination, clear).unwrap();
    assert!(destination
        .signature_library()
        .unwrap()
        .signatures
        .is_empty());
}

#[test]
fn signing_preferences_round_trip_replace_and_survive_preceding_exports() {
    const FINGERPRINT: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let source = Database::open_memory();
    source.adopt_account("person@example.com").unwrap();
    source
        .set_signing_preference(
            "person@example.com",
            "person@example.com",
            true,
            Some(FINGERPRINT),
        )
        .unwrap();
    source
        .set_signing_preference("person@example.com", "alias@example.com", false, None)
        .unwrap();
    let exported = build_export_payload(&source, payload().preferences).unwrap();
    assert_eq!(exported.signing_preferences.as_ref().map(Vec::len), Some(2));
    let encoded = encrypt(&exported, fixtures::PASSWORD).unwrap();

    let destination = Database::open_memory();
    // The destination starts from different preferences, including
    // one the export does not carry: importing replaces the set.
    destination
        .set_signing_preference("person@example.com", "alias@example.com", true, None)
        .unwrap();
    destination
        .set_signing_preference("person@example.com", "gone@example.com", true, None)
        .unwrap();
    let result =
        apply_import(&destination, decrypt(&encoded, fixtures::PASSWORD).unwrap()).unwrap();
    assert_eq!(result.signing_preference_count, 2);
    assert_eq!(
        destination.all_signing_preferences().unwrap(),
        source.all_signing_preferences().unwrap()
    );

    // An export from before signing preferences existed (the frozen
    // current fixture predates them) preserves this device's set.
    let previous = decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap();
    assert!(previous.signing_preferences.is_none());
    apply_import(&destination, previous).unwrap();
    assert_eq!(
        destination.all_signing_preferences().unwrap(),
        source.all_signing_preferences().unwrap()
    );
}

#[test]
fn signing_preferences_are_omitted_when_unset_and_validated_on_import() {
    let database = Database::open_memory();
    database.adopt_account("person@example.com").unwrap();
    let exported = build_export_payload(&database, payload().preferences).unwrap();
    assert!(exported.signing_preferences.is_none());
    assert!(serde_json::to_value(&exported)
        .unwrap()
        .get("signingPreferences")
        .is_none());

    let preference = |account_id: &str, address: &str| TransferSigningPreference {
        account_id: account_id.to_string(),
        address: address.to_string(),
        sign_by_default: true,
        certificate_fingerprint: None,
    };
    let mut candidate = payload();
    candidate.signing_preferences =
        Some(vec![preference("ghost@example.com", "ghost@example.com")]);
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains a signing preference for an unknown account"
    );
    candidate.signing_preferences = Some(vec![
        preference("person@example.com", "alias@example.com"),
        preference("person@example.com", "ALIAS@example.com"),
    ]);
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains a duplicate signing preference"
    );
    let mut bad_fingerprint = preference("person@example.com", "alias@example.com");
    bad_fingerprint.certificate_fingerprint = Some("not-a-fingerprint".to_string());
    candidate.signing_preferences = Some(vec![bad_fingerprint]);
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains an invalid signing preference"
    );
}

#[test]
fn snippets_round_trip_through_the_encrypted_transfer() {
    let mut candidate = payload();
    candidate.snippets = vec![TransferSnippet {
        id: "snippet-1".to_string(),
        name: "Zoom link".to_string(),
        body: "We can use my Zoom link: zoom.us/1234567890".to_string(),
        created_at: "2026-03-06T00:00:00Z".to_string(),
    }];
    candidate.validate().unwrap();
    let encoded = encrypt(&candidate, "correct horse").unwrap();
    let decoded = decrypt(&encoded, "correct horse").unwrap();
    assert_eq!(decoded.snippets[0].name, "Zoom link");
}

#[test]
fn an_export_from_before_snippets_existed_defaults_to_an_empty_list() {
    let mut serialized = serde_json::to_value(payload()).unwrap();
    serialized.as_object_mut().unwrap().remove("snippets");
    let decoded: TransferPayload = serde_json::from_value(serialized).unwrap();
    assert!(decoded.snippets.is_empty());
    decoded.validate().unwrap();
}

#[test]
fn validate_rejects_a_duplicate_snippet_id() {
    let mut candidate = payload();
    candidate.snippets = vec![
        TransferSnippet {
            id: "dup".to_string(),
            name: "One".to_string(),
            body: "Body one".to_string(),
            created_at: "2026-03-06T00:00:00Z".to_string(),
        },
        TransferSnippet {
            id: "dup".to_string(),
            name: "Two".to_string(),
            body: "Body two".to_string(),
            created_at: "2026-03-06T00:00:00Z".to_string(),
        },
    ];
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains a duplicate Snippet"
    );
}

#[test]
fn transfer_validates_mutes_before_checking_shared_block_ids() {
    let mut candidate = current_fixture_payload();
    let rule = &mut candidate.sender_rules.as_mut().unwrap()[0];
    candidate.blocked_senders.as_mut().unwrap()[0].id = rule.id.clone();
    rule.action = "invalid".into();
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains an invalid muted sender"
    );

    candidate.sender_rules.as_mut().unwrap()[0].action = "mute".into();
    assert_eq!(
        candidate.validate().unwrap_err(),
        "The transfer contains a duplicate blocked sender"
    );
}

#[test]
fn transfer_still_rejects_unrecognized_fields() {
    let mut serialized = serde_json::to_value(payload()).unwrap();
    serialized["preferences"]["aiFeatures"]["unexpected"] = serde_json::json!(true);

    assert!(serde_json::from_value::<TransferPayload>(serialized).is_err());
}

/// Frozen encrypted exports, one per shape each format version actually
/// shipped, reconstructed from the historical `TransferPayload` structs
/// (serde emits fields in declaration order) and sealed with the
/// unchanged argon2id + XChaCha20-Poly1305 envelope:
///
/// - `v1-initial`: first exporter (a67a66f). No account `provider`, no
///   Split Inbox `accountId`, required `classify` flag.
/// - `v1-final`: last version 1 exporter (d7fd17b). Adds account
///   `provider` and Split Inbox `accountId`.
/// - `v2-initial`: first version 2 exporter (e6bc2dc). Adds
///   `availabilityPreferences`.
/// - `v2-final`: last version 2 exporter (56d1439). Adds `accent`,
///   `actionExtraction`, and `snippets`.
/// - `v3-initial`: first version 3 exporter (29705ca). Adds `contacts`
///   and `contactEnrichment`.
/// - `v3-0.52`: last export before the fast model (0.52.0). Every field
///   through `threadChat`, no `aiFastModel`.
/// - `v3-0.66`: last export before contact birthdays and keep-in-touch
///   settings (0.66.10).
/// - `v3-0.72`: last export before calendar colors (0.72.4).
/// - `v3-0.78`: last export before contact groups (0.78.0).
/// - `v3-final`: the last version-3 exporter's output, frozen when the
///   format bumped to version 4 in Phase 1 slice 2 (IMAP provider seam).
///   A complete version-3 payload, so a version-3 export keeps full
///   round-trip regression coverage under the new version, as AGENTS.md
///   requires.
/// - `v4-final`: the last version-4 exporter's output, frozen when the
///   format bumped to version 5 in Phase 2 slice 2 (IMAP account setup).
///   A complete version-4 payload, so a version-4 export keeps full
///   import regression coverage under version 5, as AGENTS.md requires.
/// - `v4-current`: the version-4 current fixture, now frozen (kept so the
///   version-4 import path stays exercised with its original bytes).
/// - `v5-0.121`: last export before muted senders (0.121.0).
/// - `v5-0.170`: last export before writing profiles (0.171.0).
/// - `v5-0.181`: last export before availability profiles (0.182.0).
/// - `v5-0.211`: last export before blocked senders (0.211.0).
/// - `v5-0.214`: last export before minimum meeting notice (0.214.2).
/// - `v5-0.215`: last export before calendar accounts (0.215.0).
/// - `v5-0.216`: last export before contact group colors and icons (0.216.0).
/// - `v5-current`: what this build exports. The only fixture with a
///   regenerate helper (`regenerate_current_settings_transfer_fixture`).
///
/// Every file except `v5-current` is frozen: never regenerate or edit
/// it, because it stands in for a file a user already has on disk.
mod fixtures {
    pub(super) const PASSWORD: &str = "correct horse battery staple";
    pub(super) const V1_INITIAL: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v1-initial.threestrands-settings"
    );
    pub(super) const V1_FINAL: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v1-final.threestrands-settings"
    );
    pub(super) const V2_INITIAL: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v2-initial.threestrands-settings"
    );
    pub(super) const V2_FINAL: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v2-final.threestrands-settings"
    );
    pub(super) const V3_INITIAL: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v3-initial.threestrands-settings"
    );
    pub(super) const V3_0_52: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v3-0.52.threestrands-settings"
    );
    /// The last complete version-3 export, frozen at the version 3->4
    /// bump. Its bytes are the pre-bump `v3-current` fixture verbatim.
    pub(super) const V3_FINAL: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v3-final.threestrands-settings"
    );
    /// The last complete version-4 export, frozen at the version 4->5
    /// bump. Its bytes are the pre-bump `v4-current` fixture verbatim, so
    /// a build that reads version 5 must still import a real version-4
    /// file (AGENTS.md's settings-transfer compatibility rule).
    pub(super) const V4_FINAL: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v4-final.threestrands-settings"
    );
    pub(super) const V4_CURRENT: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v4-current.threestrands-settings"
    );
    pub(super) const V4_CURRENT_SALT: [u8; super::SALT_LEN] = [0x60; super::SALT_LEN];
    pub(super) const V4_CURRENT_NONCE: [u8; super::NONCE_LEN] = [0xe0; super::NONCE_LEN];
    /// What this build exports (format version 5): adds an IMAP account
    /// carrying its non-secret settings alongside the Gmail accounts, so
    /// the fixture exercises the new `TransferAccount::imap` field end to
    /// end. The only fixture with a regenerate helper
    /// (`regenerate_current_settings_transfer_fixture`).
    pub(super) const V5_0_170: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.170.threestrands-settings"
    );
    pub(super) const V5_0_181: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.181.threestrands-settings"
    );
    pub(super) const V5_0_211: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.211.threestrands-settings"
    );
    pub(super) const V5_0_214: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.214.threestrands-settings"
    );
    pub(super) const V5_0_215: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.215.threestrands-settings"
    );
    pub(super) const V5_0_132: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.132.threestrands-settings"
    );
    pub(super) const V5_0_216: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.216.threestrands-settings"
    );
    pub(super) const V5_CURRENT: &[u8] = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-current.threestrands-settings"
    );
    pub(super) const V5_CURRENT_PATH: &str =
        "tests/fixtures/settings-transfer/v5-current.threestrands-settings";
    pub(super) const V5_CURRENT_SALT: [u8; super::SALT_LEN] = [0x55; super::SALT_LEN];
    pub(super) const V5_CURRENT_NONCE: [u8; super::NONCE_LEN] = [0xd5; super::NONCE_LEN];
    /// The webview's `readExportablePreferences()` shape, shared with
    /// `src/userPreferences.test.ts`.
    pub(super) const WEBVIEW_PREFERENCES: &str =
        include_str!("../../../../tests/fixtures/settings-transfer/webview-preferences.json");
}

fn envelope_version(bytes: &[u8]) -> u32 {
    serde_json::from_slice::<EncryptedEnvelope>(bytes)
        .unwrap()
        .version
}

fn import_fixture(bytes: &[u8]) -> (Database, ImportResult) {
    let database = Database::open_memory();
    let payload = decrypt(bytes, fixtures::PASSWORD).unwrap();
    let result = apply_import(&database, payload).unwrap();
    (database, result)
}

fn accounts_of(database: &Database) -> Vec<(String, Option<String>, String, String, i64)> {
    database
        .list_accounts()
        .unwrap()
        .into_iter()
        .map(|a| (a.email, a.display_name, a.color, a.provider, a.sort_order))
        .collect()
}

fn split_owners_of(database: &Database) -> Vec<(String, String, String, String)> {
    database
        .list_split_inboxes()
        .unwrap()
        .into_iter()
        .map(|s| (s.id, s.match_kind, s.match_value, s.account_id))
        .collect()
}

fn assert_default_availability(preferences: &TransferPreferences) {
    let availability = &preferences.availability_preferences;
    assert_eq!(availability.time_zone, "UTC");
    assert_eq!(availability.default_duration_minutes, 30);
    assert_eq!(availability.slot_increment_minutes, 15);
    assert_eq!(availability.drive_time_buffer_minutes, 0);
    assert_eq!(availability.meeting_break_minutes, 0);
    assert_eq!(availability.max_meetings_per_day, 0);
    let weekdays: Vec<u8> = availability
        .working_windows
        .iter()
        .map(|w| w.weekday)
        .collect();
    assert_eq!(weekdays, vec![1, 2, 3, 4, 5]);
}

#[test]
fn frozen_v3_0_55_export_defaults_minimum_email_font_size_to_off() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v3-0.55.threestrands-settings"
    );
    let (_, result) = import_fixture(bytes);
    assert_eq!(result.preferences.email_minimum_font_size, 0);
    assert_eq!(result.preferences.font_family, "Iowan Old Style");
    assert_eq!(result.preferences.ai_fast_model, "example-fast-model");
}

#[test]
fn preceding_export_defaults_email_zoom_to_100_percent() {
    let (_, result) = import_fixture(fixtures::V4_CURRENT);
    assert_eq!(result.preferences.email_zoom, default_email_zoom());
    // The preceding schema is preserved when the new setting is unused.
    let serialized = serde_json::to_value(&result.preferences).unwrap();
    assert!(serialized.get("emailZoom").is_none());
}

#[test]
fn preceding_export_defaults_mark_read_on_open_on_and_round_trips_opt_out() {
    let (_, result) = import_fixture(fixtures::V5_CURRENT);
    assert!(result.preferences.mark_read_on_open);
    assert!(serde_json::to_value(&result.preferences)
        .unwrap()
        .get("markReadOnOpen")
        .is_none());
    let mut payload = decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap();
    payload.preferences.mark_read_on_open = false;
    let imported = decrypt(
        &encrypt(&payload, fixtures::PASSWORD).unwrap(),
        fixtures::PASSWORD,
    )
    .unwrap();
    assert!(!imported.preferences.mark_read_on_open);
    assert_eq!(
        serde_json::to_value(&imported.preferences).unwrap()["markReadOnOpen"],
        false
    );
}

#[test]
fn preceding_export_defaults_triage_choices_and_round_trips_changes() {
    let (_, result) = import_fixture(fixtures::V5_CURRENT);
    let preferences = &result.preferences;
    assert!(
        !preferences.show_total_inbox_count
            && !preferences.mark_read_on_trash
            && !preferences.mark_read_on_snooze
            && !preferences.snooze_returns_unread
    );
    assert_eq!(preferences.after_triage, "older");
    let json = serde_json::to_value(preferences).unwrap();
    for key in [
        "markReadOnTrash",
        "showTotalInboxCount",
        "markReadOnSnooze",
        "snoozeReturnsUnread",
        "afterTriage",
    ] {
        assert!(
            json.get(key).is_none(),
            "{key} should be omitted at its default"
        );
    }
    let mut payload = decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap();
    payload.preferences.mark_read_on_trash = true;
    payload.preferences.show_total_inbox_count = true;
    payload.preferences.mark_read_on_snooze = true;
    payload.preferences.snooze_returns_unread = true;
    payload.preferences.after_triage = "list".to_string();
    let imported = decrypt(
        &encrypt(&payload, fixtures::PASSWORD).unwrap(),
        fixtures::PASSWORD,
    )
    .unwrap()
    .preferences;
    assert!(
        imported.show_total_inbox_count
            && imported.mark_read_on_trash
            && imported.mark_read_on_snooze
            && imported.snooze_returns_unread
    );
    assert_eq!(imported.after_triage, "list");
}

#[test]
fn after_triage_accepts_each_choice_and_rejects_others() {
    let mut payload = decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap();
    for value in ["older", "newer", "list"] {
        payload.preferences.after_triage = value.to_string();
        assert!(payload.preferences.validate().is_ok());
    }
    for value in ["", "next", "Older"] {
        payload.preferences.after_triage = value.to_string();
        assert!(payload.preferences.validate().is_err());
    }
}

#[test]
fn email_zoom_round_trips_and_rejects_invalid_bounds() {
    let mut payload = decrypt(fixtures::V4_CURRENT, fixtures::PASSWORD).unwrap();
    for value in [50, 51, 100, 125, 199, 200] {
        payload.preferences.email_zoom = value;
        let result = decrypt(
            &encrypt(&payload, fixtures::PASSWORD).unwrap(),
            fixtures::PASSWORD,
        )
        .unwrap();
        assert_eq!(result.preferences.email_zoom, value);
    }
    for value in [49, 201, -1] {
        payload.preferences.email_zoom = value;
        assert!(payload.preferences.validate().is_err());
    }
}

#[test]
fn preceding_export_defaults_mark_read_on_archive_off_and_round_trips_opt_in() {
    let (_, result) = import_fixture(fixtures::V5_CURRENT);
    assert!(!result.preferences.mark_read_on_archive);
    assert!(serde_json::to_value(&result.preferences)
        .unwrap()
        .get("markReadOnArchive")
        .is_none());
    let mut payload = decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap();
    payload.preferences.mark_read_on_archive = true;
    let imported = decrypt(
        &encrypt(&payload, fixtures::PASSWORD).unwrap(),
        fixtures::PASSWORD,
    )
    .unwrap();
    assert!(imported.preferences.mark_read_on_archive);
}

#[test]
fn preceding_export_defaults_starred_inbox_on_and_round_trips_opt_out() {
    let (_, result) = import_fixture(fixtures::V5_CURRENT);
    assert!(result.preferences.show_starred_inbox);
    assert!(serde_json::to_value(&result.preferences)
        .unwrap()
        .get("showStarredInbox")
        .is_none());
    let mut payload = decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap();
    payload.preferences.show_starred_inbox = false;
    let imported = decrypt(
        &encrypt(&payload, fixtures::PASSWORD).unwrap(),
        fixtures::PASSWORD,
    )
    .unwrap();
    assert!(!imported.preferences.show_starred_inbox);
}

#[test]
fn preceding_export_defaults_email_text_colors_to_contrast() {
    let (_, result) = import_fixture(fixtures::V4_CURRENT);
    assert_eq!(result.preferences.email_text_colors, "contrast");
    // The preceding schema is preserved when the default is kept.
    let serialized = serde_json::to_value(&result.preferences).unwrap();
    assert!(serialized.get("emailTextColors").is_none());
}

#[test]
fn email_text_colors_round_trip_and_reject_unknown_modes() {
    let mut payload = decrypt(fixtures::V4_CURRENT, fixtures::PASSWORD).unwrap();
    for value in ["sender", "contrast", "app"] {
        payload.preferences.email_text_colors = value.to_string();
        let result = decrypt(
            &encrypt(&payload, fixtures::PASSWORD).unwrap(),
            fixtures::PASSWORD,
        )
        .unwrap();
        assert_eq!(result.preferences.email_text_colors, value);
    }
    for value in ["", "invert", "Contrast"] {
        payload.preferences.email_text_colors = value.to_string();
        assert!(payload.preferences.validate().is_err());
    }
}

#[test]
fn minimum_email_font_size_round_trips_and_rejects_invalid_bounds() {
    let mut payload = decrypt(fixtures::V4_CURRENT, fixtures::PASSWORD).unwrap();
    for value in [0, 12, 18, 32] {
        payload.preferences.email_minimum_font_size = value;
        let result = decrypt(
            &encrypt(&payload, fixtures::PASSWORD).unwrap(),
            fixtures::PASSWORD,
        )
        .unwrap();
        assert_eq!(result.preferences.email_minimum_font_size, value);
    }
    for value in [-1, 1, 11, 33] {
        payload.preferences.email_minimum_font_size = value;
        assert!(payload.preferences.validate().is_err());
    }
}

#[test]
fn frozen_v1_initial_export_imports_with_migrated_defaults() {
    assert_eq!(envelope_version(fixtures::V1_INITIAL), 1);
    let (database, result) = import_fixture(fixtures::V1_INITIAL);

    let preferences = &result.preferences;
    assert_eq!(preferences.theme, "dark");
    assert_eq!(preferences.accent, "purple");
    assert_eq!(preferences.font_scale, 110);
    assert_eq!(preferences.font_family, "Georgia");
    assert_eq!(preferences.auto_read_delay_seconds, 3);
    assert!(preferences.load_remote_images);
    assert_eq!(
        preferences.selected_account_id.as_deref(),
        Some("legacy@example.com")
    );
    assert!(matches!(preferences.ai_provider, AiProvider::Anthropic));
    assert_eq!(preferences.ai_model, "example-model-v1");
    assert_eq!(preferences.ai_endpoint, "");
    let features = &preferences.ai_features;
    assert!(features.draft_assist && features.summarize && features.classify);
    assert!(!features.action_extraction && !features.contact_enrichment);
    assert!(
        !features.proactive_briefs
            && !features.proactive_known_senders_only
            && !features.thread_chat
    );
    assert_default_availability(preferences);

    assert_eq!(
        (
            result.account_count,
            result.split_inbox_count,
            result.snippet_count,
            result.contact_count
        ),
        (2, 1, 0, 0)
    );
    assert_eq!(
        accounts_of(&database),
        vec![
            (
                "legacy@example.com".into(),
                Some("Legacy Person".into()),
                "#4285F4".into(),
                "gmail".into(),
                0
            ),
            (
                "second@example.org".into(),
                None,
                "#0F9D58".into(),
                "gmail".into(),
                1
            ),
        ]
    );
    assert!(database
        .list_accounts()
        .unwrap()
        .iter()
        .all(|a| a.status == "needs_reauth"));
    // Version 1 Split Inboxes were global; the owner migrates to the first account.
    assert_eq!(
        split_owners_of(&database),
        vec![(
            "split-v1".into(),
            "domain".into(),
            "shop.example.com".into(),
            "legacy@example.com".into()
        )]
    );
    assert!(database.list_snippets().unwrap().is_empty());
    assert!(database.list_saved_contact_profiles().unwrap().is_empty());
    assert_eq!(database.retention_days().unwrap(), Some(90));
}

#[test]
fn frozen_v1_final_export_keeps_explicit_split_inbox_owners() {
    assert_eq!(envelope_version(fixtures::V1_FINAL), 1);
    let (database, result) = import_fixture(fixtures::V1_FINAL);

    let preferences = &result.preferences;
    assert_eq!(preferences.theme, "light");
    assert_eq!(preferences.accent, "purple");
    assert_eq!(preferences.font_scale, 95);
    assert_eq!(preferences.auto_read_delay_seconds, 0);
    assert!(!preferences.load_remote_images);
    assert_eq!(preferences.selected_account_id, None);
    assert!(matches!(preferences.ai_provider, AiProvider::OpenRouter));
    assert_eq!(preferences.ai_model, "example/model");
    assert_eq!(preferences.ai_endpoint, "https://api.example.test/v1");
    assert!(!preferences.ai_features.draft_assist && preferences.ai_features.summarize);
    assert!(!preferences.ai_features.classify);
    assert_default_availability(preferences);

    assert_eq!(
        accounts_of(&database),
        vec![
            (
                "owner@example.com".into(),
                Some("Owner".into()),
                "#DB4437".into(),
                "gmail".into(),
                0
            ),
            (
                "work@example.org".into(),
                Some("Work".into()),
                "#F4B400".into(),
                "gmail".into(),
                1
            ),
        ]
    );
    assert_eq!(
        split_owners_of(&database),
        vec![
            (
                "split-owned".into(),
                "label".into(),
                "Team".into(),
                "work@example.org".into()
            ),
            (
                "split-unowned".into(),
                "pattern".into(),
                "newsletter".into(),
                "owner@example.com".into()
            ),
        ]
    );
    assert_eq!(database.retention_days().unwrap(), None);
}

#[test]
fn frozen_v2_initial_export_imports_availability_without_later_fields() {
    assert_eq!(envelope_version(fixtures::V2_INITIAL), 2);
    let (database, result) = import_fixture(fixtures::V2_INITIAL);

    let preferences = &result.preferences;
    assert_eq!(preferences.theme, "system");
    assert_eq!(preferences.accent, "purple");
    assert_eq!(preferences.font_family, "Inter");
    assert!(matches!(preferences.ai_provider, AiProvider::OpenAi));
    assert!(preferences.ai_features.draft_assist);
    assert!(!preferences.ai_features.action_extraction);
    let availability = &preferences.availability_preferences;
    assert_eq!(availability.time_zone, "America/New_York");
    assert_eq!(availability.default_duration_minutes, 45);
    assert_eq!(availability.slot_increment_minutes, 15);
    assert_eq!(availability.drive_time_buffer_minutes, 0);
    let windows: Vec<(u8, &str, &str)> = availability
        .working_windows
        .iter()
        .map(|w| (w.weekday, w.start.as_str(), w.end.as_str()))
        .collect();
    assert_eq!(windows, vec![(1, "08:30", "16:30"), (3, "10:00", "18:00")]);

    assert_eq!(
        (
            result.account_count,
            result.split_inbox_count,
            result.snippet_count,
            result.contact_count
        ),
        (1, 1, 0, 0)
    );
    assert_eq!(
        split_owners_of(&database),
        vec![(
            "split-v2".into(),
            "domain".into(),
            "calendar.example.com".into(),
            "planner@example.com".into()
        )]
    );
    assert_eq!(database.retention_days().unwrap(), Some(30));
}

#[test]
fn frozen_v2_final_export_imports_accent_actions_and_snippets() {
    assert_eq!(envelope_version(fixtures::V2_FINAL), 2);
    let (database, result) = import_fixture(fixtures::V2_FINAL);

    let preferences = &result.preferences;
    assert_eq!(preferences.accent, "teal");
    assert!(matches!(preferences.ai_provider, AiProvider::Fireworks));
    assert_eq!(preferences.ai_model, "accounts/example/models/demo");
    assert!(preferences.ai_features.action_extraction);
    assert!(!preferences.ai_features.contact_enrichment);
    assert_eq!(
        preferences.availability_preferences.time_zone,
        "Europe/Berlin"
    );
    assert_eq!(
        preferences.availability_preferences.working_windows.len(),
        2
    );
    assert_eq!(
        preferences
            .availability_preferences
            .default_duration_minutes,
        60
    );

    assert_eq!(
        (
            result.account_count,
            result.split_inbox_count,
            result.snippet_count,
            result.contact_count
        ),
        (1, 0, 1, 0)
    );
    let snippets = database.list_snippets().unwrap();
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0].id, "snippet-v2");
    assert_eq!(snippets[0].name, "Scheduling");
    assert_eq!(
        snippets[0].body,
        "<p>Here is my calendar:</p>\n<p>https://calendar.example.com/writer</p>"
    );
    assert_eq!(snippets[0].created_at, "2026-09-21T15:00:00+00:00");
    assert!(database.list_saved_contact_profiles().unwrap().is_empty());
    assert_eq!(database.retention_days().unwrap(), Some(365));
}

#[test]
fn frozen_v3_initial_export_imports_contacts_without_proactive_or_chat_flags() {
    assert_eq!(envelope_version(fixtures::V3_INITIAL), 3);
    let (database, result) = import_fixture(fixtures::V3_INITIAL);

    let preferences = &result.preferences;
    assert_eq!(preferences.accent, "graphite");
    assert!(matches!(preferences.ai_provider, AiProvider::Custom));
    assert_eq!(preferences.ai_endpoint, "https://llm.example.test/v1");
    let features = &preferences.ai_features;
    assert!(features.contact_enrichment && features.summarize);
    assert!(
        !features.proactive_briefs
            && !features.proactive_known_senders_only
            && !features.thread_chat
    );

    assert_eq!(result.contact_count, 1);
    let contacts = database.list_saved_contact_profiles().unwrap();
    assert_eq!(contacts.len(), 1);
    let contact = &contacts[0];
    assert_eq!(contact.id, "contact-v3");
    assert_eq!(contact.display_name.as_deref(), Some("Ada Example"));
    assert_eq!(contact.role.as_deref(), Some("Engineer"));
    assert_eq!(contact.company.as_deref(), Some("Example Co"));
    assert_eq!(contact.location.as_deref(), Some("Remote"));
    assert_eq!(contact.bio.as_deref(), Some("Writes compilers."));
    assert_eq!(contact.notes.as_deref(), Some("Met at the conference."));
    assert_eq!(contact.links, vec!["https://ada.example.com".to_string()]);
    assert_eq!(contact.photo_data, None);
    assert!(contact.favorite);
    let mut addresses = contact.addresses.clone();
    addresses.sort();
    assert_eq!(
        addresses,
        vec![
            "ada.work@example.org".to_string(),
            "ada@example.com".to_string()
        ]
    );
    assert_eq!(
        accounts_of(&database),
        vec![(
            "contacts@example.com".into(),
            None,
            "#0F9D58".into(),
            "gmail".into(),
            0
        )]
    );
    assert_eq!(database.retention_days().unwrap(), None);
}

/// The payload behind `v4-current`: every field this build knows about,
/// set away from its default so a dropped or renamed field is visible.
fn current_fixture_payload() -> TransferPayload {
    TransferPayload {
        signatures: Some(crate::signatures::SignatureLibrary {
            signatures: vec![crate::signatures::tests::template("work-signature")],
            defaults: vec![crate::signatures::tests::defaults(
                "current@example.com",
                "",
                Some("work-signature"),
                None,
            )],
        }),
        version: VERSION,
        exported_at: "2026-09-29T12:00:00+00:00".to_string(),
        preferences: TransferPreferences {
            theme: "dark".to_string(),
            accent: "amber".to_string(),
            font_scale: 125,
            font_family: "Iowan Old Style".to_string(),
            email_minimum_font_size: 18,
            email_zoom: default_email_zoom(),
            email_text_colors: default_email_text_colors(),
            mark_read_on_archive: false,
            mark_read_on_open: true,
            mark_read_on_trash: false,
            show_total_inbox_count: false,
            mark_read_on_snooze: false,
            snooze_returns_unread: false,
            after_triage: default_after_triage(),
            auto_read_delay_seconds: 15,
            show_starred_inbox: true,
            load_remote_images: true,
            selected_account_id: Some("current@example.com".to_string()),
            ai_provider: AiProvider::Anthropic,
            ai_model: "example-model-v3".to_string(),
            ai_fast_model: "example-fast-model".to_string(),
            ai_endpoint: String::new(),
            ai_custom_endpoints: Vec::new(),
            ai_custom_endpoint_id: None,
            ai_features: AiFeaturePreferences {
                draft_assist: true,
                summarize: true,
                action_extraction: true,
                contact_enrichment: true,
                classify: false,
                proactive_briefs: true,
                proactive_known_senders_only: true,
                thread_chat: true,
                meeting_assistance: false,
                commitment_verification: false,
            },
            availability_preferences: AvailabilityPreferences {
                time_zone: "Asia/Tokyo".to_string(),
                working_windows: vec![crate::models::AvailabilityWindow {
                    weekday: 0,
                    start: "07:00".to_string(),
                    end: "11:00".to_string(),
                }],
                default_duration_minutes: 25,
                slot_increment_minutes: 5,
                drive_time_buffer_minutes: 30,
                minimum_notice_minutes: 60,
                meeting_break_minutes: 15,
                max_meetings_per_day: 3,
            },
            calendar_colors: CalendarColors::from([
                (
                    "current@example.com".to_string(),
                    BTreeMap::from([
                        ("current@example.com".to_string(), "teal".to_string()),
                        (
                            "team@group.calendar.google.com".to_string(),
                            "coral".to_string(),
                        ),
                    ]),
                ),
                (
                    "other@example.net".to_string(),
                    BTreeMap::from([("other@example.net".to_string(), "gray".to_string())]),
                ),
            ]),
            writing_profiles: WritingProfiles::from([(
                "current@example.com".to_string(),
                WritingProfile {
                    about_you: "CEO of a consulting firm.\nI write to prospective clients."
                        .to_string(),
                    review_instructions: "Push for one specific next step.".to_string(),
                },
            )]),
            meeting_summary_instructions: String::new(),
            availability_profiles: AvailabilityProfiles {
                default_profile: AvailabilityProfileName {
                    id: "default".to_string(),
                    name: "Work".to_string(),
                },
                other_profiles: vec![AvailabilityProfile {
                    id: "church".to_string(),
                    name: "Church".to_string(),
                    working_windows: vec![
                        crate::models::AvailabilityWindow {
                            weekday: 2,
                            start: "18:30".to_string(),
                            end: "21:00".to_string(),
                        },
                        crate::models::AvailabilityWindow {
                            weekday: 6,
                            start: "08:00".to_string(),
                            end: "12:00".to_string(),
                        },
                    ],
                    default_duration_minutes: 60,
                    drive_time_buffer_minutes: 15,
                }],
                meeting_type_profiles: BTreeMap::new(),
                account_defaults: BTreeMap::from([(
                    "other@example.net".to_string(),
                    "church".to_string(),
                )]),
            },
        },
        accounts: vec![
            TransferAccount {
                email: "current@example.com".to_string(),
                nickname: Some("Work".to_string()),
                display_name: Some("Current".to_string()),
                color: "#123ABC".to_string(),
                provider: "gmail".to_string(),
                sort_order: 0,
                imap: None,
                imap_label_bindings: Vec::new(),
                gmail_imap_converted: false,
            },
            TransferAccount {
                email: "other@example.net".to_string(),
                nickname: None,
                display_name: None,
                color: "#ABCDEF".to_string(),
                provider: "gmail".to_string(),
                sort_order: 1,
                imap: None,
                imap_label_bindings: Vec::new(),
                gmail_imap_converted: false,
            },
            // An IMAP account carrying its non-secret settings — the
            // version-5 addition. No password: that is keychain-only.
            TransferAccount {
                email: "me@proton.me".to_string(),
                nickname: None,
                display_name: Some("Proton".to_string()),
                color: "#6D4AFF".to_string(),
                provider: "imap".to_string(),
                sort_order: 2,
                imap_label_bindings: Vec::new(),
                gmail_imap_converted: false,
                imap: Some(crate::provider::imap::ImapAccountSettings {
                    imap_host: "127.0.0.1".to_string(),
                    imap_port: 1143,
                    imap_security: crate::provider::imap::SecurityMode::StartTls,
                    imap_username: "me@proton.me".to_string(),
                    smtp_host: "127.0.0.1".to_string(),
                    smtp_port: 1025,
                    smtp_security: crate::provider::imap::SecurityMode::StartTls,
                    smtp_username: "me@proton.me".to_string(),
                    mailbox_overrides: std::collections::BTreeMap::new(),
                    archive_mailbox: Some("Archive".to_string()),
                    label_storage: crate::provider::imap::LabelStorage::Folders,
                    label_container: Some("Labels".to_string()),
                    identities: vec![crate::provider::imap::Identity {
                        address: "me@proton.me".to_string(),
                        display_name: Some("Me".to_string()),
                        ..Default::default()
                    }],
                    pinned_fingerprints: std::collections::BTreeMap::from([(
                        "127.0.0.1:1143".to_string(),
                        "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:\
                             AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99"
                            .to_string(),
                    )]),
                    server_saves_sent: true,
                    attachment_download_mode:
                        crate::provider::imap::AttachmentDownloadMode::Automatic,
                    auth_method: crate::provider::imap::ImapAuthMethod::Password,
                }),
            },
        ],
        split_inboxes: vec![TransferSplitInbox {
            id: "split-current".to_string(),
            name: "Builds".to_string(),
            match_kind: "pattern".to_string(),
            match_value: "build failed".to_string(),
            sort_order: 0,
            created_at: "2026-09-28T08:00:00+00:00".to_string(),
            account_id: "other@example.net".to_string(),
            label_bindings: Vec::new(),
        }],
        snippets: vec![TransferSnippet {
            id: "snippet-current".to_string(),
            name: "Thanks".to_string(),
            body: "<p>Thanks!</p>".to_string(),
            created_at: "2026-09-27T08:00:00+00:00".to_string(),
        }],
        contacts: vec![TransferContact {
            id: "contact-current".to_string(),
            display_name: Some("Grace Example".to_string()),
            role: None,
            company: Some("Example Navy".to_string()),
            location: None,
            bio: None,
            notes: Some("Prefers email.".to_string()),
            links: vec![],
            photo_data: None,
            favorite: false,
            addresses: vec!["grace@example.com".to_string()],
            birthday: Some("12-09".to_string()),
            keep_in_touch: TransferKeepInTouch {
                interval_days: Some(30),
                started_at: Some("2026-09-01T09:00:00+00:00".to_string()),
                snoozed_until: Some("2026-10-20T09:00:00+00:00".to_string()),
                snoozed_at: Some("2026-09-28T09:00:00+00:00".to_string()),
                last_touch_at: Some("2026-09-15T09:00:00+00:00".to_string()),
            },
            time_zone: None,
            phone: None,
        }],
        retention_days: Some(365),
        contact_groups: Some(vec![TransferContactGroup {
            id: "group-current".to_string(),
            name: "Navy friends".to_string(),
            color: Some("teal".to_string()),
            icon: Some("briefcase".to_string()),
            member_ids: vec!["contact-current".to_string()],
            created_at: "2026-09-26T08:00:00+00:00".to_string(),
        }]),
        sender_rules: Some(vec![TransferSenderRule {
            id: "rule-current".to_string(),
            account_id: "current@example.com".to_string(),
            match_kind: "address".to_string(),
            match_value: "news@launch.example".to_string(),
            action: "mute".to_string(),
            created_at: "2026-09-27T08:00:00+00:00".to_string(),
        }]),
        blocked_senders: Some(vec![TransferBlockedSender {
            id: "block-current".to_string(),
            account_id: "current@example.com".to_string(),
            address: "prize@lottery.example".to_string(),
            created_at: "2026-09-28T08:00:00+00:00".to_string(),
            last_matched_at: Some("2026-10-02T08:00:00Z".to_string()),
        }]),
        calendar_accounts: vec![
            TransferCalendarAccount {
                email: "current@example.com".to_string(),
                provider: "google".to_string(),
                sort_order: 0,
                calendar_ids: Some(vec![
                    "current@example.com".to_string(),
                    "team@group.calendar.google.com".to_string(),
                ]),
                availability_calendar_ids: Some(vec!["current@example.com".to_string()]),
            },
            // Never chose calendars on the exporting device: the ids
            // stay absent so an import leaves the destination's own
            // (un)initialized state alone.
            TransferCalendarAccount {
                email: "side@example.com".to_string(),
                provider: "google".to_string(),
                sort_order: 1,
                calendar_ids: None,
                availability_calendar_ids: None,
            },
        ],
        signing_preferences: None,
    }
}

fn seal_current_fixture() -> Vec<u8> {
    let plaintext = serde_json::to_vec(&current_fixture_payload()).unwrap();
    seal(
        &plaintext,
        fixtures::PASSWORD,
        &fixtures::V5_CURRENT_SALT,
        &fixtures::V5_CURRENT_NONCE,
    )
    .unwrap()
}

#[test]
fn frozen_v5_0_140_export_defaults_drive_time_to_none_and_preserves_availability() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.140.threestrands-settings"
    );
    let (_, result) = import_fixture(bytes);
    let availability = result.preferences.availability_preferences;
    assert_eq!(availability.drive_time_buffer_minutes, 0);
    assert_eq!(availability.time_zone, "Asia/Tokyo");
    assert_eq!(availability.slot_increment_minutes, 5);
    assert_eq!(availability.working_windows[0].start, "07:00");
}

#[test]
fn transfer_rejects_excessive_drive_time() {
    let mut payload = current_fixture_payload();
    payload
        .preferences
        .availability_preferences
        .drive_time_buffer_minutes = crate::availability::MAX_DRIVE_TIME_BUFFER_MINUTES + 1;
    assert!(payload.validate().is_err());
}

#[test]
fn transfers_renamed_and_retired_imap_label_bindings_and_reads_previous_exports() {
    use crate::db::imap::label_edits::ImapLabelBinding;
    let (previous, _) = import_fixture(fixtures::V5_CURRENT);
    let email = "me@proton.me";
    assert!(previous.imap_label_bindings(email).unwrap().is_empty());
    let mut payload = current_fixture_payload();
    let bindings = vec![
        ImapLabelBinding {
            label_id: "folder:Old".into(),
            mailbox: Some("Revised".into()),
            uidvalidity: Some(54),
        },
        ImapLabelBinding {
            label_id: "lf:Archived".into(),
            mailbox: None,
            uidvalidity: None,
        },
    ];
    let account = payload
        .accounts
        .iter_mut()
        .find(|account| account.email == email)
        .unwrap();
    account.imap_label_bindings = bindings.clone();
    let bytes = encrypt(&payload, fixtures::PASSWORD).unwrap();
    let (destination, _) = import_fixture(&bytes);
    assert_eq!(destination.imap_label_bindings(email).unwrap(), bindings);
    let old = decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap();
    apply_import(&destination, old).unwrap();
    assert_eq!(destination.imap_label_bindings(email).unwrap(), bindings);
}

#[test]
fn transfers_device_local_split_bindings_and_reads_the_previous_v5_export() {
    use crate::db::split_inboxes::SplitLabelBinding;

    let mut payload = current_fixture_payload();
    let baseline_rule = payload.split_inboxes[0].id.clone();
    let (previous, _) = import_fixture(fixtures::V5_CURRENT);
    assert!(previous
        .split_label_bindings(&baseline_rule)
        .unwrap()
        .is_empty());

    let email = "me@proton.me";
    let account = payload
        .accounts
        .iter_mut()
        .find(|item| item.email == email)
        .unwrap();
    let imap = account.imap.as_mut().unwrap();
    imap.imap_host = "imap.gmail.com".into();
    imap.imap_username = email.into();
    account.gmail_imap_converted = true;
    let split = &mut payload.split_inboxes[0];
    split.account_id = email.into();
    split.match_kind = "label".into();
    split.match_value = "Label_26".into();
    split.label_bindings = vec![SplitLabelBinding {
        provider: "imap".into(),
        label_id: Some("folder:Projects/Orchard".into()),
    }];
    let expected = split.label_bindings.clone();
    let bytes = encrypt(&payload, fixtures::PASSWORD).unwrap();
    let (destination, _) = import_fixture(&bytes);
    assert!(destination.is_gmail_imap_conversion(email).unwrap());
    assert_eq!(
        destination.split_label_bindings(&baseline_rule).unwrap(),
        expected
    );
    assert_eq!(
        destination.list_split_inboxes().unwrap()[0].match_value,
        "Label_26"
    );
    assert_eq!(
        destination
            .local_split_inbox(&baseline_rule)
            .unwrap()
            .match_value,
        "folder:Projects/Orchard"
    );
}

#[test]
fn frozen_v5_current_export_imports_every_current_field() {
    assert_eq!(envelope_version(fixtures::V5_CURRENT), VERSION);
    let (database, result) = import_fixture(fixtures::V5_CURRENT);
    assert_eq!(
        database
            .get_account("current@example.com")
            .unwrap()
            .unwrap()
            .nickname
            .as_deref(),
        Some("Work")
    );

    let preferences = &result.preferences;
    assert_eq!(preferences.accent, "amber");
    assert_eq!(preferences.ai_model, "example-model-v3");
    assert_eq!(preferences.ai_fast_model, "example-fast-model");
    assert_eq!(preferences.font_family, "Iowan Old Style");
    assert_eq!(preferences.email_minimum_font_size, 18);
    assert_eq!(preferences.auto_read_delay_seconds, 15);
    let features = &preferences.ai_features;
    assert!(features.draft_assist && features.summarize && features.action_extraction);
    assert!(features.contact_enrichment && features.proactive_briefs);
    assert!(features.proactive_known_senders_only && features.thread_chat);
    assert!(!features.classify);
    assert_eq!(preferences.availability_preferences.time_zone, "Asia/Tokyo");
    assert_eq!(
        preferences.availability_preferences.slot_increment_minutes,
        5
    );
    assert_eq!(
        preferences
            .availability_preferences
            .drive_time_buffer_minutes,
        30
    );
    assert_eq!(
        preferences.calendar_colors,
        current_fixture_payload().preferences.calendar_colors
    );
    assert_eq!(
        preferences.calendar_colors["current@example.com"]["team@group.calendar.google.com"],
        "coral"
    );
    assert_eq!(
        preferences.writing_profiles,
        current_fixture_payload().preferences.writing_profiles
    );
    assert_eq!(
        preferences.availability_profiles,
        current_fixture_payload().preferences.availability_profiles
    );
    assert_eq!(
        preferences.availability_profiles.account_defaults["other@example.net"],
        "church"
    );

    // Version 5 adds a third account (IMAP) carrying its settings.
    assert_eq!(
        (
            result.account_count,
            result.split_inbox_count,
            result.snippet_count,
            result.contact_count
        ),
        (3, 1, 1, 1)
    );
    assert_eq!(result.contact_group_count, 1);
    assert_eq!(result.calendar_account_count, 2);
    let calendar_accounts = database.list_calendar_accounts().unwrap();
    assert_eq!(
        calendar_accounts
            .iter()
            .map(|account| (
                account.email.as_str(),
                account.status.as_str(),
                account.sort_order
            ))
            .collect::<Vec<_>>(),
        vec![
            ("current@example.com", "needs_reauth", 0),
            ("side@example.com", "needs_reauth", 1),
        ]
    );
    assert_eq!(
        database.calendar_selection("current@example.com").unwrap(),
        Some(vec![
            "current@example.com".to_string(),
            "team@group.calendar.google.com".to_string(),
        ])
    );
    assert_eq!(
        database
            .availability_calendar_selection("current@example.com")
            .unwrap(),
        Some(vec!["current@example.com".to_string()])
    );
    // The second account never chose calendars, so nothing is written.
    assert_eq!(
        database.calendar_selection("side@example.com").unwrap(),
        None
    );
    assert_eq!(
        database
            .availability_calendar_selection("side@example.com")
            .unwrap(),
        None
    );
    let groups = database.list_contact_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].id, "group-current");
    assert_eq!(groups[0].name, "Navy friends");
    assert_eq!(groups[0].member_ids, vec!["contact-current".to_string()]);
    assert_eq!(groups[0].color.as_deref(), Some("teal"));
    assert_eq!(groups[0].icon.as_deref(), Some("briefcase"));
    assert_eq!(groups[0].created_at, "2026-09-26T08:00:00+00:00");
    assert_eq!(
        accounts_of(&database),
        vec![
            (
                "current@example.com".into(),
                Some("Current".into()),
                "#123ABC".into(),
                "gmail".into(),
                0
            ),
            (
                "other@example.net".into(),
                None,
                "#ABCDEF".into(),
                "gmail".into(),
                1
            ),
            (
                "me@proton.me".into(),
                Some("Proton".into()),
                "#6D4AFF".into(),
                "imap".into(),
                2
            ),
        ]
    );
    // The IMAP account's non-secret settings imported into the table; the
    // password is NOT present anywhere in the export.
    let imap = database
        .imap_account_settings("me@proton.me")
        .unwrap()
        .unwrap();
    assert_eq!(imap.imap_host, "127.0.0.1");
    assert_eq!(imap.imap_port, 1143);
    assert_eq!(
        imap.imap_security,
        crate::provider::imap::SecurityMode::StartTls
    );
    assert_eq!(
        imap.label_storage,
        crate::provider::imap::LabelStorage::Folders
    );
    assert_eq!(imap.label_container.as_deref(), Some("Labels"));
    assert_eq!(imap.identities.len(), 1);
    assert_eq!(imap.identities[0].address, "me@proton.me");
    assert_eq!(imap.pinned_fingerprints.len(), 1);
    assert!(imap.server_saves_sent);
    // The per-device Sent-copy DETECTION result is LOCAL state, never part
    // of the transfer format (unlike server_saves_sent, the user override
    // just asserted). An imported IMAP account must therefore carry no
    // detection row — detection re-runs on the new device's first send.
    let detection_rows: i64 = database
        .test_connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM imap_sent_copy_detection", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        detection_rows, 0,
        "an exported/imported IMAP account must contain no Sent-copy detection state"
    );
    // The two Gmail accounts have no IMAP settings row.
    assert!(database
        .imap_account_settings("current@example.com")
        .unwrap()
        .is_none());
    // No password string leaked into the serialized export.
    let plaintext =
        String::from_utf8(serde_json::to_vec(&current_fixture_payload()).unwrap()).unwrap();
    assert!(
        !plaintext.contains("password"),
        "a password must never appear in the export"
    );

    assert_eq!(
        split_owners_of(&database),
        vec![(
            "split-current".into(),
            "pattern".into(),
            "build failed".into(),
            "other@example.net".into()
        )]
    );
    assert_eq!(
        database.signature_library().unwrap().signatures[0].text,
        "work-signature"
    );
    assert_eq!(
        database.signature_library().unwrap().defaults[0]
            .new_signature_id
            .as_deref(),
        Some("work-signature")
    );
    assert_eq!(database.list_snippets().unwrap()[0].body, "<p>Thanks!</p>");
    let contacts = database.list_saved_contact_profiles().unwrap();
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].company.as_deref(), Some("Example Navy"));
    assert_eq!(contacts[0].addresses, vec!["grace@example.com".to_string()]);
    assert_eq!(contacts[0].birthday.as_deref(), Some("12-09"));
    let kit = &contacts[0].keep_in_touch;
    assert_eq!(kit.interval_days, Some(30));
    assert_eq!(kit.started_at.as_deref(), Some("2026-09-01T09:00:00+00:00"));
    assert_eq!(
        kit.snoozed_until.as_deref(),
        Some("2026-10-20T09:00:00+00:00")
    );
    assert_eq!(kit.snoozed_at.as_deref(), Some("2026-09-28T09:00:00+00:00"));
    assert_eq!(
        kit.last_touch_at.as_deref(),
        Some("2026-09-15T09:00:00+00:00")
    );
    assert_eq!(database.retention_days().unwrap(), Some(365));
    assert_eq!(result.sender_rule_count, 1);
    let rules = database.list_sender_rules().unwrap();
    assert_eq!(
        (rules[0].account_id.as_str(), rules[0].match_value.as_str()),
        ("current@example.com", "news@launch.example")
    );
}

// ---- Phase 4 run 2 (F): identity-list transfer regression coverage.
//      No schema change, no format-version change — these pin that the
//      ordered identity list survives export->import and that the identity
//      ACCESSOR behaves correctly on imported data (including pre-schema
//      exports with no `identities` key and hostile stored addresses). ----

/// Build the version-5 fixture but with a MULTI-identity IMAP account, so
/// the ordered list (with a display name) is what round-trips.
fn multi_identity_fixture() -> TransferPayload {
    let mut payload = current_fixture_payload();
    let imap = payload
        .accounts
        .iter_mut()
        .find(|a| a.provider == "imap")
        .and_then(|a| a.imap.as_mut())
        .expect("the fixture has an IMAP account");
    imap.identities = vec![
        crate::provider::imap::Identity {
            address: "me@proton.me".into(),
            display_name: Some("Me".into()),
            ..Default::default()
        },
        crate::provider::imap::Identity {
            address: "work@proton.me".into(),
            display_name: Some("Work".into()),
            reply_to: Some("team@proton.me".into()),
            is_default: true,
        },
    ];
    payload
}

#[test]
fn a_multi_identity_list_round_trips_through_the_encrypted_export() {
    let payload = multi_identity_fixture();
    payload.validate().unwrap();
    let encoded = encrypt(&payload, "correct horse").unwrap();
    let path = crate::db::test_support::TempDbPath::new();
    let database = Database::open(&path.path).unwrap();
    apply_import(&database, decrypt(&encoded, "correct horse").unwrap()).unwrap();
    let imap = database
        .imap_account_settings("me@proton.me")
        .unwrap()
        .unwrap();
    assert_eq!(imap.identities.len(), 2);
    assert_eq!(imap.identities[0].address, "me@proton.me");
    assert_eq!(imap.identities[1].address, "work@proton.me");
    assert_eq!(imap.identities[1].display_name.as_deref(), Some("Work"));
    assert_eq!(imap.identities[0].reply_to, None);
    assert!(!imap.identities[0].is_default);
    assert_eq!(
        imap.identities[1].reply_to.as_deref(),
        Some("team@proton.me")
    );
    assert!(imap.identities[1].is_default);
    // The accessor built from the imported settings keeps order and the
    // login first.
    let identities = crate::provider::imap::account_identities("me@proton.me", &imap.identities);
    assert_eq!(
        identities
            .iter()
            .map(|i| i.address.as_str())
            .collect::<Vec<_>>(),
        vec!["me@proton.me", "work@proton.me"]
    );
}

#[test]
fn an_export_with_no_identities_key_imports_and_the_accessor_yields_the_login_first() {
    // Serialize the fixture, then REMOVE the `identities` key from the IMAP
    // account to simulate an export produced before the list existed (the
    // field is `#[serde(default)]`, so a missing key is a legal empty list).
    let mut value = serde_json::to_value(current_fixture_payload()).unwrap();
    let accounts = value["accounts"].as_array_mut().unwrap();
    for account in accounts {
        if let Some(imap) = account.get_mut("imap") {
            if imap.is_object() {
                imap.as_object_mut().unwrap().remove("identities");
            }
        }
    }
    let decoded: TransferPayload = serde_json::from_value(value).unwrap();
    decoded.validate().unwrap();
    let imap = decoded
        .accounts
        .iter()
        .find(|a| a.provider == "imap")
        .and_then(|a| a.imap.as_ref())
        .unwrap();
    assert!(imap.identities.is_empty(), "no key => empty stored list");
    // The accessor still yields the login address, first.
    let identities = crate::provider::imap::account_identities("me@proton.me", &imap.identities);
    assert_eq!(identities.len(), 1);
    assert_eq!(identities[0].address, "me@proton.me");
}

#[test]
fn a_hostile_imported_identity_is_dropped_by_the_accessor_without_failing_import() {
    // An imported export carries a hostile stored identity address. The
    // IMPORT itself does not reject it (existing import validation does not
    // inspect identity addresses — see the report), but the identity
    // ACCESSOR drops it, so it can never become a From address.
    let mut payload = current_fixture_payload();
    {
        let imap = payload
            .accounts
            .iter_mut()
            .find(|a| a.provider == "imap")
            .and_then(|a| a.imap.as_mut())
            .unwrap();
        imap.identities = vec![
            crate::provider::imap::Identity {
                address: "me@proton.me".into(),
                display_name: None,
                ..Default::default()
            },
            crate::provider::imap::Identity {
                address: "evil@proton.me\r\nRCPT TO:<x@y>".into(),
                display_name: Some("Nope".into()),
                ..Default::default()
            },
        ];
    }
    // Import does not reject the whole export over the hostile entry.
    payload.validate().unwrap();
    let encoded = encrypt(&payload, "correct horse").unwrap();
    let path = crate::db::test_support::TempDbPath::new();
    let database = Database::open(&path.path).unwrap();
    apply_import(&database, decrypt(&encoded, "correct horse").unwrap()).unwrap();
    let imap = database
        .imap_account_settings("me@proton.me")
        .unwrap()
        .unwrap();
    // The hostile entry is stored verbatim (import does not sanitize) ...
    assert_eq!(imap.identities.len(), 2);
    // ... but the accessor DROPS it, leaving only the valid login.
    let identities = crate::provider::imap::account_identities("me@proton.me", &imap.identities);
    assert_eq!(
        identities
            .iter()
            .map(|i| i.address.as_str())
            .collect::<Vec<_>>(),
        vec!["me@proton.me"],
        "the hostile identity is dropped by the accessor"
    );
}

/// AGENTS.md's settings-transfer rule, exercised against the real frozen
/// bytes: a complete VERSION-4 export (produced before this slice existed,
/// so it has NO `imap` key on any account) must still import cleanly under
/// VERSION-5 code, defaulting every account to a Gmail-shaped row with no
/// IMAP settings. This is the regression test the brief requires for the
/// 4->5 bump.
#[test]
fn a_frozen_v4_export_still_imports_under_v5_code() {
    // The frozen file is a genuine version-4 envelope, not version 5.
    assert_eq!(envelope_version(fixtures::V4_FINAL), 4);
    assert!(envelope_version(fixtures::V4_FINAL) < VERSION);
    let (database, result) = import_fixture(fixtures::V4_FINAL);
    // Both version-4 accounts import as Gmail with no IMAP settings row —
    // the `imap` field defaulted to None exactly like a Gmail account.
    assert_eq!(result.account_count, 2);
    for account in database.list_accounts().unwrap() {
        assert_eq!(account.provider, "gmail");
        assert!(
            database
                .imap_account_settings(&account.email)
                .unwrap()
                .is_none(),
            "a version-4 account must import with no IMAP settings"
        );
    }
}

/// AGENTS.md requires a regression test for exports produced by the
/// preceding schema whenever the transfer format version is bumped. The
/// format bumped 3 -> 4 in Phase 1 slice 2; `v3-final` is the last
/// complete version-3 export, and it must still import in full under the
/// new version. The payload is identical to `v4-current` except for the
/// `version` field, so every field is covered here too.
#[test]
fn frozen_v3_final_export_still_imports_in_full_under_version_4() {
    assert_eq!(envelope_version(fixtures::V3_FINAL), 3);
    let (database, result) = import_fixture(fixtures::V3_FINAL);

    let preferences = &result.preferences;
    assert_eq!(preferences.accent, "amber");
    assert_eq!(preferences.ai_model, "example-model-v3");
    assert_eq!(preferences.ai_fast_model, "example-fast-model");
    assert_eq!(preferences.email_minimum_font_size, 18);
    let features = &preferences.ai_features;
    assert!(features.draft_assist && features.summarize && features.action_extraction);
    assert!(features.contact_enrichment && features.proactive_briefs);
    assert!(features.proactive_known_senders_only && features.thread_chat);
    assert!(!features.classify);
    assert_eq!(preferences.availability_preferences.time_zone, "Asia/Tokyo");
    assert_eq!(
        (
            result.account_count,
            result.split_inbox_count,
            result.snippet_count,
            result.contact_count
        ),
        (2, 1, 1, 1)
    );
    assert_eq!(result.contact_group_count, 1);
    assert_eq!(
        accounts_of(&database),
        vec![
            (
                "current@example.com".into(),
                Some("Current".into()),
                "#123ABC".into(),
                "gmail".into(),
                0
            ),
            (
                "other@example.net".into(),
                None,
                "#ABCDEF".into(),
                "gmail".into(),
                1
            ),
        ]
    );
    assert_eq!(database.retention_days().unwrap(), Some(365));
}

#[test]
fn frozen_v3_0_66_export_imports_contacts_without_birthday_or_keep_in_touch() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v3-0.66.threestrands-settings"
    );
    assert_eq!(envelope_version(bytes), 3);
    let (database, result) = import_fixture(bytes);
    assert_eq!(result.contact_count, 1);
    let contacts = database.list_saved_contact_profiles().unwrap();
    assert_eq!(contacts[0].company.as_deref(), Some("Example Navy"));
    assert_eq!(contacts[0].notes.as_deref(), Some("Prefers email."));
    assert_eq!(contacts[0].birthday, None);
    assert_eq!(
        contacts[0].keep_in_touch,
        crate::models::KeepInTouch::default()
    );
    assert_eq!(contacts[0].keep_in_touch_due_at, None);
    assert_eq!(contacts[0].time_zone, None);
}

#[test]
fn frozen_v3_0_72_export_imports_without_calendar_colors() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v3-0.72.threestrands-settings"
    );
    assert_eq!(envelope_version(bytes), 3);
    let (_, result) = import_fixture(bytes);
    result.preferences.validate().unwrap();
    assert!(result.preferences.calendar_colors.is_empty());
    assert_eq!(result.preferences.accent, "amber");
    assert_eq!(
        result.preferences.availability_preferences.time_zone,
        "Asia/Tokyo"
    );
    assert_eq!(result.contact_count, 1);
}

#[test]
fn frozen_v3_0_78_export_imports_without_contact_groups_and_keeps_local_ones() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v3-0.78.threestrands-settings"
    );
    assert_eq!(envelope_version(bytes), 3);
    let database = Database::open_memory();
    database
        .create_contact_group(
            "Local group",
            &[],
            &["local@example.com".into()],
            None,
            None,
        )
        .unwrap();
    let payload = decrypt(bytes, fixtures::PASSWORD).unwrap();
    assert!(payload.contact_groups.is_none());
    let result = apply_import(&database, payload).unwrap();
    assert_eq!((result.contact_count, result.contact_group_count), (1, 0));
    assert_eq!(
        result.preferences.calendar_colors,
        current_fixture_payload().preferences.calendar_colors
    );
    let groups = database.list_contact_groups().unwrap();
    assert_eq!(
        groups
            .iter()
            .map(|group| group.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Local group"]
    );
    // Import replaced the address book, so the local member is gone while the group stays.
    assert!(groups[0].member_ids.is_empty());
}

#[test]
fn importing_contact_groups_replaces_the_local_ones() {
    let database = Database::open_memory();
    database
        .create_contact_group("Local group", &[], &[], None, None)
        .unwrap();
    apply_import(&database, current_fixture_payload()).unwrap();
    let names = database
        .list_contact_groups()
        .unwrap()
        .into_iter()
        .map(|group| group.name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["Navy friends"]);
    let mut empty = current_fixture_payload();
    empty.contact_groups = Some(Vec::new());
    apply_import(&database, empty).unwrap();
    assert!(database.list_contact_groups().unwrap().is_empty());
}

#[test]
fn transfer_rejects_invalid_contact_groups() {
    fn group(payload: &mut TransferPayload) -> &mut TransferContactGroup {
        &mut payload.contact_groups.as_mut().unwrap()[0]
    }
    let mutations: [fn(&mut TransferPayload); 9] = [
        |p| p.contact_groups.as_mut().unwrap()[0].name = " ".into(),
        |p| {
            p.contact_groups.as_mut().unwrap()[0].name =
                "x".repeat(crate::db::contact_groups::MAX_GROUP_NAME + 1)
        },
        |p| p.contact_groups.as_mut().unwrap()[0].id = String::new(),
        |p| p.contact_groups.as_mut().unwrap()[0].color = Some("#ff0000".into()),
        |p| p.contact_groups.as_mut().unwrap()[0].icon = Some("users".into()),
        |p| p.contact_groups.as_mut().unwrap()[0].member_ids = vec!["not-in-this-export".into()],
        |p| {
            p.contact_groups.as_mut().unwrap()[0].member_ids =
                vec!["contact-current".into(), "contact-current".into()]
        },
        |p| {
            let copy = p.contact_groups.as_ref().unwrap()[0].clone();
            p.contact_groups
                .as_mut()
                .unwrap()
                .push(TransferContactGroup {
                    id: "group-2".into(),
                    name: "NAVY FRIENDS".into(),
                    ..copy
                });
        },
        |p| {
            let copy = p.contact_groups.as_ref().unwrap()[0].clone();
            p.contact_groups
                .as_mut()
                .unwrap()
                .push(TransferContactGroup {
                    name: "Other".into(),
                    ..copy
                });
        },
    ];
    for (index, mutate) in mutations.iter().enumerate() {
        let mut payload = current_fixture_payload();
        mutate(&mut payload);
        assert!(
            payload.validate().is_err(),
            "mutation {index} should be rejected"
        );
    }
    let mut edge = current_fixture_payload();
    group(&mut edge).name = "x".repeat(crate::db::contact_groups::MAX_GROUP_NAME);
    edge.validate().unwrap();
    // An empty style id in a file is the default, not an error.
    let mut empty_style = current_fixture_payload();
    group(&mut empty_style).color = Some(String::new());
    group(&mut empty_style).icon = Some(String::new());
    empty_style.validate().unwrap();
    let mut unknown = serde_json::to_value(current_fixture_payload()).unwrap();
    unknown["contactGroups"][0]["unexpected"] = serde_json::json!(true);
    assert!(serde_json::from_value::<TransferPayload>(unknown).is_err());
}

#[test]
fn frozen_v5_0_170_export_imports_without_writing_profiles() {
    assert_eq!(envelope_version(fixtures::V5_0_170), VERSION);
    let (_, result) = import_fixture(fixtures::V5_0_170);
    result.preferences.validate().unwrap();
    assert!(result.preferences.writing_profiles.is_empty());
    assert_eq!(
        result.preferences.calendar_colors,
        current_fixture_payload().preferences.calendar_colors
    );
}

#[test]
fn frozen_v5_0_181_export_imports_with_only_the_default_availability_profile() {
    assert_eq!(envelope_version(fixtures::V5_0_181), VERSION);
    let (_, result) = import_fixture(fixtures::V5_0_181);
    result.preferences.validate().unwrap();
    assert!(result.preferences.availability_profiles.is_default());
    // The default profile keeps the hours the export carried.
    let availability = &result.preferences.availability_preferences;
    assert_eq!(availability.time_zone, "Asia/Tokyo");
    assert_eq!(availability.working_windows[0].start, "07:00");
    assert_eq!(
        availability.minimum_notice_minutes,
        crate::models::DEFAULT_MINIMUM_NOTICE_MINUTES,
        "this export predates the setting"
    );
    assert_eq!(
        result.preferences.writing_profiles,
        current_fixture_payload().preferences.writing_profiles
    );
}

#[test]
fn frozen_v5_0_214_export_imports_without_minimum_notice() {
    assert_eq!(envelope_version(fixtures::V5_0_214), VERSION);
    let (_, result) = import_fixture(fixtures::V5_0_214);
    result.preferences.validate().unwrap();
    assert_eq!(
        result
            .preferences
            .availability_preferences
            .minimum_notice_minutes,
        crate::models::DEFAULT_MINIMUM_NOTICE_MINUTES,
        "the last export before the setting omits it"
    );
    // Everything else in the preceding export still round-trips.
    let expected = &current_fixture_payload()
        .preferences
        .availability_preferences;
    let actual = &result.preferences.availability_preferences;
    assert_eq!(actual.time_zone, expected.time_zone);
    assert_eq!(actual.working_windows.len(), expected.working_windows.len());
    assert_eq!(
        actual.default_duration_minutes,
        expected.default_duration_minutes
    );
    assert_eq!(
        actual.drive_time_buffer_minutes,
        expected.drive_time_buffer_minutes
    );
}

#[test]
fn the_last_released_export_imports_without_break_or_daily_limit() {
    // 0.215.0 is the last release; it predates both settings.
    assert_eq!(envelope_version(fixtures::V5_0_215), VERSION);
    let (_, result) = import_fixture(fixtures::V5_0_215);
    result.preferences.validate().unwrap();
    let availability = &result.preferences.availability_preferences;
    assert_eq!(
        availability.meeting_break_minutes, 0,
        "the last export before the settings omits them"
    );
    assert_eq!(availability.max_meetings_per_day, 0);
    // Everything else in the preceding export still round-trips.
    let expected = &current_fixture_payload()
        .preferences
        .availability_preferences;
    assert_eq!(availability.time_zone, expected.time_zone);
    assert_eq!(
        availability.working_windows.len(),
        expected.working_windows.len()
    );
    assert_eq!(
        availability.default_duration_minutes,
        expected.default_duration_minutes
    );
    assert_eq!(
        availability.drive_time_buffer_minutes,
        expected.drive_time_buffer_minutes
    );
    assert_eq!(
        availability.minimum_notice_minutes,
        expected.minimum_notice_minutes
    );
}

#[test]
fn transfer_omits_availability_profiles_when_only_the_default_exists() {
    let mut payload = current_fixture_payload();
    payload.preferences.availability_profiles = AvailabilityProfiles::default();
    let serialized = serde_json::to_value(&payload.preferences).unwrap();
    assert!(serialized.get("availabilityProfiles").is_none());
    assert!(serialized.get("availabilityPreferences").is_some());

    // Renaming the default profile alone is worth carrying.
    payload
        .preferences
        .availability_profiles
        .default_profile
        .name = "Work".to_string();
    let serialized = serde_json::to_value(&payload.preferences).unwrap();
    assert_eq!(
        serialized["availabilityProfiles"]["defaultProfile"]["name"],
        "Work"
    );
}

/// The drive time buffer became one shared setting, but exports keep writing it on
/// every profile (equal to the shared value) so older versions still read it, and
/// exports made when each profile had its own, including a larger one on a non-default
/// profile, still validate and reach the webview unchanged for it to migrate.
#[test]
fn profile_drive_time_buffers_stay_in_the_export_and_a_larger_one_still_imports() {
    let mut payload = current_fixture_payload();
    payload
        .preferences
        .availability_preferences
        .drive_time_buffer_minutes = 0;
    payload.preferences.availability_profiles.other_profiles[0].drive_time_buffer_minutes = 45;
    payload.preferences.validate().unwrap();
    let serialized = serde_json::to_value(&payload.preferences).unwrap();
    assert_eq!(
        serialized["availabilityProfiles"]["otherProfiles"][0]["driveTimeBufferMinutes"],
        45
    );
    assert_eq!(
        serialized["availabilityPreferences"]["driveTimeBufferMinutes"],
        0
    );
    let restored: TransferPreferences = serde_json::from_value(serialized).unwrap();
    restored.validate().unwrap();
    assert_eq!(
        restored.availability_profiles.other_profiles[0].drive_time_buffer_minutes,
        45
    );

    payload.preferences.availability_profiles.other_profiles[0].drive_time_buffer_minutes =
        crate::availability::MAX_DRIVE_TIME_BUFFER_MINUTES + 1;
    assert!(payload.preferences.validate().is_err());
}

#[test]
fn meeting_type_profiles_round_trip_and_preceding_profiles_still_import() {
    let mut payload = current_fixture_payload();
    let prior = serde_json::to_value(&payload.preferences).unwrap();
    assert!(prior["availabilityProfiles"]
        .get("meetingTypeProfiles")
        .is_none());
    let imported: TransferPreferences = serde_json::from_value(prior).unwrap();
    imported.validate().unwrap();
    assert!(imported
        .availability_profiles
        .meeting_type_profiles
        .is_empty());

    payload
        .preferences
        .availability_profiles
        .meeting_type_profiles = BTreeMap::from([("lunch".into(), "church".into())]);
    payload.preferences.validate().unwrap();
    let serialized = serde_json::to_value(&payload.preferences).unwrap();
    let restored: TransferPreferences = serde_json::from_value(serialized).unwrap();
    assert_eq!(
        restored.availability_profiles.meeting_type_profiles["lunch"],
        "church"
    );
    for (kind, id) in [("unknown", "church"), ("lunch", "missing")] {
        payload
            .preferences
            .availability_profiles
            .meeting_type_profiles = BTreeMap::from([(kind.into(), id.into())]);
        assert!(payload.preferences.validate().is_err());
    }
}

#[test]
fn transfer_rejects_invalid_availability_profiles() {
    let invalid: [fn(&mut AvailabilityProfiles); 9] = [
        |profiles| profiles.other_profiles[0].name = "work".to_string(),
        |profiles| profiles.other_profiles[0].name = " Church".to_string(),
        |profiles| profiles.other_profiles[0].name = String::new(),
        |profiles| {
            profiles.other_profiles[0].name =
                "C".repeat(crate::availability::MAX_AVAILABILITY_PROFILE_NAME_CHARS + 1)
        },
        |profiles| profiles.other_profiles[0].id = "default".to_string(),
        |profiles| {
            profiles.other_profiles[0].drive_time_buffer_minutes =
                crate::availability::MAX_DRIVE_TIME_BUFFER_MINUTES + 1
        },
        |profiles| {
            profiles
                .account_defaults
                .insert("other@example.net".to_string(), "deleted".to_string());
        },
        |profiles| {
            profiles
                .account_defaults
                .insert("Upper@Example.net".to_string(), "church".to_string());
        },
        |profiles| {
            let template = profiles.other_profiles[0].clone();
            profiles.other_profiles = (0..crate::availability::MAX_AVAILABILITY_PROFILES)
                .map(|index| AvailabilityProfile {
                    id: format!("p{index}"),
                    name: format!("Profile {index}"),
                    ..template.clone()
                })
                .collect();
            profiles.account_defaults.clear();
        },
    ];
    for change in invalid {
        let mut payload = current_fixture_payload();
        change(&mut payload.preferences.availability_profiles);
        assert!(
            payload.validate().is_err(),
            "{:?}",
            payload.preferences.availability_profiles
        );
    }
}

#[test]
fn transfer_accepts_the_most_availability_profiles_with_names_at_the_limit() {
    let mut payload = current_fixture_payload();
    let profiles = &mut payload.preferences.availability_profiles;
    let template = profiles.other_profiles[0].clone();
    profiles.other_profiles = (1..crate::availability::MAX_AVAILABILITY_PROFILES)
        .map(|index| AvailabilityProfile {
            id: format!("p{index}"),
            // Multi-byte characters count once, as they do in the name field.
            name: format!(
                "{index}{}",
                "é".repeat(crate::availability::MAX_AVAILABILITY_PROFILE_NAME_CHARS - 1)
            ),
            ..template.clone()
        })
        .collect();
    profiles.account_defaults =
        BTreeMap::from([("other@example.net".to_string(), "p1".to_string())]);
    payload.validate().unwrap();
}

#[test]
fn transfer_omits_writing_profiles_when_none_are_set() {
    let mut payload = current_fixture_payload();
    payload.preferences.writing_profiles.clear();
    let serialized = serde_json::to_value(&payload).unwrap();
    // Earlier builds reject unknown fields.
    assert!(serialized["preferences"].get("writingProfiles").is_none());
}

#[test]
fn transfer_bounds_writing_profiles() {
    let about = crate::ai::MAX_WRITING_PROFILE_ABOUT_CHARS;
    let instructions = crate::ai::MAX_WRITING_PROFILE_INSTRUCTIONS_CHARS;
    let profile = |about_you: String, review_instructions: String| WritingProfile {
        about_you,
        review_instructions,
    };
    for (length, ok) in [(about - 1, true), (about, true), (about + 1, false)] {
        let mut payload = current_fixture_payload();
        payload.preferences.writing_profiles = WritingProfiles::from([(
            "a@example.com".into(),
            profile("é".repeat(length), String::new()),
        )]);
        assert_eq!(payload.preferences.validate().is_ok(), ok, "about {length}");
    }
    for (length, ok) in [
        (instructions - 1, true),
        (instructions, true),
        (instructions + 1, false),
    ] {
        let mut payload = current_fixture_payload();
        payload.preferences.writing_profiles = WritingProfiles::from([(
            "a@example.com".into(),
            profile(String::new(), "é".repeat(length)),
        )]);
        assert_eq!(
            payload.preferences.validate().is_ok(),
            ok,
            "instructions {length}"
        );
    }
    for (count, ok) in [
        (MAX_WRITING_PROFILES, true),
        (MAX_WRITING_PROFILES + 1, false),
    ] {
        let mut payload = current_fixture_payload();
        payload.preferences.writing_profiles = (0..count)
            .map(|index| {
                (
                    format!("account-{index}@example.com"),
                    profile("CEO".into(), String::new()),
                )
            })
            .collect();
        assert_eq!(
            payload.preferences.validate().is_ok(),
            ok,
            "{count} profiles"
        );
    }
    let invalid: [(String, WritingProfile); 5] = [
        (
            "Upper@Example.com".into(),
            profile("CEO".into(), String::new()),
        ),
        (" ".into(), profile("CEO".into(), String::new())),
        (
            "x".repeat(MAX_WRITING_PROFILE_ACCOUNT_LENGTH + 1),
            profile("CEO".into(), String::new()),
        ),
        ("a@example.com".into(), profile(" \n".into(), " ".into())),
        (
            "a@example.com".into(),
            profile("CEO\u{0}".into(), String::new()),
        ),
    ];
    for (account, value) in invalid {
        let mut payload = current_fixture_payload();
        payload.preferences.writing_profiles = WritingProfiles::from([(account.clone(), value)]);
        assert!(payload.preferences.validate().is_err(), "{account}");
    }
    let mut unknown = serde_json::to_value(current_fixture_payload()).unwrap();
    unknown["preferences"]["writingProfiles"]["current@example.com"]["persona"] =
        serde_json::json!("x");
    assert!(serde_json::from_value::<TransferPayload>(unknown).is_err());
}

#[test]
fn transfer_omits_empty_meeting_summary_instructions_and_bounds_non_empty() {
    let mut payload = current_fixture_payload();
    payload.preferences.meeting_summary_instructions.clear();
    let serialized = serde_json::to_value(&payload).unwrap();
    assert!(serialized["preferences"]
        .get("meetingSummaryInstructions")
        .is_none());

    // Preceding exports without meetingSummaryInstructions deserialize cleanly.
    let (_, imported_legacy) = import_fixture(fixtures::V5_0_181);
    imported_legacy.preferences.validate().unwrap();
    assert_eq!(imported_legacy.preferences.meeting_summary_instructions, "");

    let limit = crate::recording::policy::MAX_RECAP_INSTRUCTIONS_CHARS;
    for (length, ok) in [(limit - 1, true), (limit, true), (limit + 1, false)] {
        let mut candidate = current_fixture_payload();
        candidate.preferences.meeting_summary_instructions = "é".repeat(length);
        assert_eq!(candidate.preferences.validate().is_ok(), ok, "len {length}");
    }

    let mut with_control = current_fixture_payload();
    with_control.preferences.meeting_summary_instructions = "Good\n\tBad\u{0}".into();
    assert!(with_control.preferences.validate().is_err());

    let mut multiline = current_fixture_payload();
    multiline.preferences.meeting_summary_instructions =
        "Overview first.\n\n**Topics**\n- Key risks".into();
    multiline.preferences.validate().unwrap();
    let roundtrip: TransferPayload =
        serde_json::from_value(serde_json::to_value(&multiline).unwrap()).unwrap();
    assert_eq!(
        roundtrip.preferences.meeting_summary_instructions,
        "Overview first.\n\n**Topics**\n- Key risks"
    );

    // Wire compatibility: exports from older builds may carry CRLF line
    // endings. They remain valid; only unsupported controls are rejected.
    let mut older_wire = current_fixture_payload();
    older_wire.preferences.meeting_summary_instructions =
        "Overview first.\r\n\tKeep the tab".into();
    older_wire.preferences.validate().unwrap();
}

#[test]
fn meeting_summary_export_strips_unsupported_controls_from_local_text() {
    let mut preferences = current_fixture_payload().preferences;
    preferences.meeting_summary_instructions = "Keep\n\tlines\u{0}and\u{7f}controls".into();
    let sanitized = sanitize_local_export_preferences(preferences);
    assert_eq!(
        sanitized.meeting_summary_instructions,
        "Keep\n\tlinesandcontrols"
    );
    sanitized.validate().unwrap();

    // An explicit reset stays empty and keeps the field out of the bundle.
    let mut reset = current_fixture_payload().preferences;
    reset.meeting_summary_instructions.clear();
    let sanitized_reset = sanitize_local_export_preferences(reset);
    assert!(sanitized_reset.meeting_summary_instructions.is_empty());
    sanitized_reset.validate().unwrap();
    let serialized = serde_json::to_value(&sanitized_reset).unwrap();
    assert!(serialized.get("meetingSummaryInstructions").is_none());
}

#[test]
fn transfer_omits_calendar_colors_when_none_are_set() {
    let mut payload = current_fixture_payload();
    payload.preferences.calendar_colors.clear();
    let serialized = serde_json::to_value(&payload).unwrap();
    // Earlier builds reject unknown fields, so an export without colors
    // must not mention them.
    assert!(serialized["preferences"].get("calendarColors").is_none());
}

#[test]
fn transfer_accepts_calendar_colors_up_to_the_limit() {
    let mut payload = current_fixture_payload();
    let calendars = (0..MAX_CALENDAR_COLORS)
        .map(|index| {
            (
                format!("calendar-{index}"),
                CALENDAR_COLOR_IDS[index % 16].to_string(),
            )
        })
        .collect();
    payload.preferences.calendar_colors =
        CalendarColors::from([("current@example.com".to_string(), calendars)]);
    payload.preferences.validate().unwrap();

    payload
        .preferences
        .calendar_colors
        .get_mut("current@example.com")
        .unwrap()
        .insert("one-too-many".to_string(), "red".to_string());
    assert!(payload.preferences.validate().is_err());

    let mut split = current_fixture_payload();
    split.preferences.calendar_colors.clear();
    for account in 0..2 {
        let calendars = (0..MAX_CALENDAR_COLORS / 2 + account)
            .map(|index| (format!("calendar-{index}"), "red".to_string()))
            .collect();
        split
            .preferences
            .calendar_colors
            .insert(format!("account-{account}@example.com"), calendars);
    }
    assert!(
        split.preferences.validate().is_err(),
        "the limit counts calendars across every account"
    );
}

#[test]
fn transfer_rejects_calendar_colors_outside_the_palette() {
    let account = "current@example.com".to_string();
    let invalid: [(String, String, String); 7] = [
        (account.clone(), "primary".into(), "#123456".into()),
        (
            account.clone(),
            "primary".into(),
            "red; background-image: url(https://tracker.example/x)".into(),
        ),
        (account.clone(), "primary".into(), "Red".into()),
        (account.clone(), "primary".into(), String::new()),
        (account.clone(), " ".into(), "red".into()),
        (
            account.clone(),
            "x".repeat(MAX_CALENDAR_ID_LENGTH + 1),
            "red".into(),
        ),
        (
            "x".repeat(MAX_CALENDAR_ACCOUNT_LENGTH + 1),
            "primary".into(),
            "red".into(),
        ),
    ];
    for (account_id, calendar_id, color_id) in invalid {
        let mut payload = current_fixture_payload();
        payload.preferences.calendar_colors =
            CalendarColors::from([(account_id, BTreeMap::from([(calendar_id, color_id)]))]);
        assert!(payload.preferences.validate().is_err());
    }
    let mut empty_account = current_fixture_payload();
    empty_account
        .preferences
        .calendar_colors
        .insert("empty@example.com".into(), BTreeMap::new());
    assert!(empty_account.preferences.validate().is_err());

    let mut edge = current_fixture_payload();
    edge.preferences.calendar_colors = CalendarColors::from([(
        "x".repeat(MAX_CALENDAR_ACCOUNT_LENGTH),
        BTreeMap::from([("y".repeat(MAX_CALENDAR_ID_LENGTH), "gray".to_string())]),
    )]);
    edge.preferences.validate().unwrap();
}

#[test]
fn transfer_rejects_invalid_birthdays_and_keep_in_touch_settings() {
    let valid = current_fixture_payload();
    valid.validate().unwrap();
    let invalid: [fn(&mut TransferContact); 6] = [
        |contact| contact.time_zone = Some("Mars/Olympus".into()),
        |contact| contact.birthday = Some("13-01".into()),
        |contact| contact.birthday = Some("1850-01-01".into()),
        |contact| contact.keep_in_touch.interval_days = Some(0),
        |contact| {
            contact.keep_in_touch.interval_days =
                Some(crate::db::contacts::MAX_KEEP_IN_TOUCH_DAYS + 1)
        },
        |contact| contact.keep_in_touch.snoozed_until = Some("next week".into()),
    ];
    for mutate in invalid {
        let mut payload = current_fixture_payload();
        mutate(&mut payload.contacts[0]);
        assert!(payload.validate().is_err());
    }
    let mut edge = current_fixture_payload();
    edge.contacts[0].birthday = Some("02-29".into());
    edge.contacts[0].keep_in_touch.interval_days =
        Some(crate::db::contacts::MAX_KEEP_IN_TOUCH_DAYS);
    edge.validate().unwrap();
    let mut unknown = serde_json::to_value(current_fixture_payload()).unwrap();
    unknown["contacts"][0]["keepInTouch"]["unexpected"] = serde_json::json!(1);
    assert!(serde_json::from_value::<TransferPayload>(unknown).is_err());
}

#[test]
fn a_contact_phone_round_trips_validates_and_is_left_out_when_unset() {
    let mut payload = current_fixture_payload();
    let unset = serde_json::to_value(&payload).unwrap();
    assert!(unset["contacts"][0].get("phone").is_none());
    payload.contacts[0].phone = Some("+1 (555) 123-4567".into());
    payload.validate().unwrap();
    let json = serde_json::to_value(&payload).unwrap();
    assert_eq!(json["contacts"][0]["phone"], "+1 (555) 123-4567");
    let back: TransferPayload = serde_json::from_value(json).unwrap();
    assert_eq!(back.contacts[0].phone.as_deref(), Some("+1 (555) 123-4567"));
    // An export from before the field, with no key at all, still reads.
    let old: TransferPayload = serde_json::from_value(unset).unwrap();
    assert_eq!(old.contacts[0].phone, None);
    for invalid in [
        "abc",
        "12",
        "555-1234\nINJECTED",
        &"5".repeat(crate::db::contacts::MAX_PHONE_LENGTH + 1),
    ] {
        let mut bad = current_fixture_payload();
        bad.contacts[0].phone = Some(invalid.to_string());
        assert!(bad.validate().is_err(), "{invalid}");
    }
}

#[test]
fn a_remembered_contact_timezone_round_trips_and_is_left_out_when_unset() {
    let mut payload = current_fixture_payload();
    let unset = serde_json::to_value(&payload).unwrap();
    assert!(unset["contacts"][0].get("timeZone").is_none());
    payload.contacts[0].time_zone = Some("Europe/London".into());
    payload.validate().unwrap();
    let json = serde_json::to_value(&payload).unwrap();
    assert_eq!(json["contacts"][0]["timeZone"], "Europe/London");
    let back: TransferPayload = serde_json::from_value(json).unwrap();
    assert_eq!(back.contacts[0].time_zone.as_deref(), Some("Europe/London"));
    // An export from before the field, with no key at all, still reads.
    let old: TransferPayload = serde_json::from_value(unset).unwrap();
    assert_eq!(old.contacts[0].time_zone, None);
}

#[test]
fn frozen_v3_0_52_export_imports_without_a_fast_model() {
    assert_eq!(envelope_version(fixtures::V3_0_52), 3);
    let (database, result) = import_fixture(fixtures::V3_0_52);

    let preferences = &result.preferences;
    preferences.validate().unwrap();
    assert!(matches!(preferences.ai_provider, AiProvider::Anthropic));
    assert_eq!(preferences.ai_model, "example-model-v3");
    assert_eq!(preferences.ai_fast_model, "");
    let features = &preferences.ai_features;
    assert!(features.contact_enrichment && features.thread_chat && features.proactive_briefs);
    assert_eq!(preferences.availability_preferences.time_zone, "Asia/Tokyo");
    assert_eq!(
        (
            result.account_count,
            result.split_inbox_count,
            result.snippet_count,
            result.contact_count
        ),
        (2, 1, 1, 1)
    );
    assert_eq!(database.retention_days().unwrap(), Some(365));
}

#[test]
fn frozen_v5_0_121_export_imports_without_sender_rules_and_keeps_local_ones() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.121.threestrands-settings"
    );
    assert_eq!(envelope_version(bytes), VERSION);
    let database = Database::open_memory();
    database.adopt_account("current@example.com").unwrap();
    let local = database
        .mute_sender("current@example.com", "domain", "local.example", &[])
        .unwrap()
        .rule;
    let payload = decrypt(bytes, fixtures::PASSWORD).unwrap();
    assert!(payload.sender_rules.is_none());
    let result = apply_import(&database, payload).unwrap();
    assert_eq!(result.sender_rule_count, 0);
    assert_eq!(
        result.contact_group_count, 1,
        "every earlier field still imports"
    );
    assert_eq!(database.list_sender_rules().unwrap(), vec![local]);
}

/// Marks spam from `sender` in a conversation of `account`, which blocks
/// the sender, and returns the block.
fn block_by_marking_spam(
    database: &Database,
    account: &str,
    sender: &str,
) -> crate::models::SenderRule {
    let mut message =
        crate::db::test_support::message(sender, sender, "2026-10-01T09:00:00Z", "Win");
    message.from = sender.to_string();
    message.to = vec![account.to_string()];
    message.labels = vec!["INBOX".to_string()];
    database.upsert_thread(account, &[message]).unwrap();
    let changes = database
        .apply_user_mutations(
            &[crate::models::ThreadMutation::Spam {
                thread_id: format!("{account}:{sender}"),
                value: true,
            }],
            None,
        )
        .unwrap();
    changes.written[0].clone()
}

#[test]
fn frozen_v5_0_211_export_imports_without_blocked_senders_and_keeps_local_ones() {
    assert_eq!(envelope_version(fixtures::V5_0_211), VERSION);
    let database = Database::open_memory();
    database.adopt_account("current@example.com").unwrap();
    let local = block_by_marking_spam(&database, "current@example.com", "local@spam.example");
    let payload = decrypt(fixtures::V5_0_211, fixtures::PASSWORD).unwrap();
    assert!(payload.blocked_senders.is_none());
    let result = apply_import(&database, payload).unwrap();
    assert_eq!(
        result.sender_rule_count, 1,
        "its muted sender still imports"
    );
    let rules = database.list_sender_rules().unwrap();
    let blocks = rules
        .iter()
        .filter(|rule| rule.action == "block")
        .map(|rule| rule.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(blocks, vec![local.id]);
    assert!(
        rules
            .iter()
            .any(|rule| rule.action == "mute" && rule.match_value == "news@launch.example"),
        "the file's mutes replace the local ones without touching blocks"
    );
}

#[test]
fn frozen_v5_0_215_export_imports_without_calendar_accounts_and_keeps_local_ones() {
    assert_eq!(envelope_version(fixtures::V5_0_215), VERSION);
    let database = Database::open_memory();
    database
        .adopt_calendar_account("local-cal@example.com")
        .unwrap();
    database
        .set_calendar_selection("local-cal@example.com", &["local-primary".into()])
        .unwrap();
    database
        .set_availability_calendar_selection("local-cal@example.com", &["local-primary".into()])
        .unwrap();
    let payload = decrypt(fixtures::V5_0_215, fixtures::PASSWORD).unwrap();
    assert!(payload.calendar_accounts.is_empty());
    let result = apply_import(&database, payload).unwrap();
    assert_eq!(result.calendar_account_count, 0);
    let accounts = database.list_calendar_accounts().unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].email, "local-cal@example.com");
    assert_eq!(accounts[0].status, "connected");
    assert_eq!(
        database
            .calendar_selection("local-cal@example.com")
            .unwrap(),
        Some(vec!["local-primary".to_string()])
    );
    assert_eq!(
        database
            .availability_calendar_selection("local-cal@example.com")
            .unwrap(),
        Some(vec!["local-primary".to_string()])
    );
}

#[test]
fn frozen_v5_0_216_export_imports_with_unstyled_groups() {
    assert_eq!(envelope_version(fixtures::V5_0_216), VERSION);
    let payload = decrypt(fixtures::V5_0_216, fixtures::PASSWORD).unwrap();
    let groups = payload.contact_groups.as_deref().unwrap();
    assert_eq!(groups.len(), 1);
    assert!(groups[0].color.is_none() && groups[0].icon.is_none());
    let (database, result) = import_fixture(fixtures::V5_0_216);
    assert_eq!(result.contact_group_count, 1);
    let imported = database.list_contact_groups().unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].name, "Navy friends");
    assert!(imported[0].color.is_none() && imported[0].icon.is_none());
}

#[test]
fn calendar_accounts_import_as_needs_reauth_and_never_downgrade_connected() {
    let database = Database::open_memory();
    apply_import(&database, current_fixture_payload()).unwrap();
    let imported = database
        .get_calendar_account("current@example.com")
        .unwrap()
        .unwrap();
    assert_eq!(imported.status, "needs_reauth");

    // Reconnecting here, then importing the same file again, leaves the
    // connection and this device's choices alone.
    database
        .adopt_calendar_account("current@example.com")
        .unwrap();
    database
        .set_calendar_selection("current@example.com", &["mine".into()])
        .unwrap();
    database
        .set_availability_calendar_selection("current@example.com", &["mine-avail".into()])
        .unwrap();
    apply_import(&database, current_fixture_payload()).unwrap();
    let kept = database
        .get_calendar_account("current@example.com")
        .unwrap()
        .unwrap();
    assert_eq!(kept.status, "connected");
    assert_eq!(
        database.calendar_selection("current@example.com").unwrap(),
        Some(vec!["mine".to_string()])
    );
    assert_eq!(
        database
            .availability_calendar_selection("current@example.com")
            .unwrap(),
        Some(vec!["mine-avail".to_string()])
    );

    // Matching ignores case: the stored spelling stays the one row.
    let database = Database::open_memory();
    database.adopt_calendar_account("Cal@Example.com").unwrap();
    let mut payload = current_fixture_payload();
    payload.calendar_accounts = vec![TransferCalendarAccount {
        email: "cal@example.com".to_string(),
        provider: "google".to_string(),
        sort_order: 0,
        calendar_ids: Some(vec!["imported".to_string()]),
        availability_calendar_ids: None,
    }];
    apply_import(&database, payload).unwrap();
    let accounts = database.list_calendar_accounts().unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].email, "Cal@Example.com");
    assert_eq!(accounts[0].status, "connected");
    assert_eq!(
        database.calendar_selection("Cal@Example.com").unwrap(),
        Some(vec!["imported".to_string()])
    );
}

#[test]
fn calendar_selections_import_only_into_new_or_uninitialized_rows() {
    let payload_with = |calendar_ids: Option<Vec<String>>, availability: Option<Vec<String>>| {
        let mut payload = current_fixture_payload();
        payload.calendar_accounts = vec![TransferCalendarAccount {
            email: "cal@example.com".to_string(),
            provider: "google".to_string(),
            sort_order: 0,
            calendar_ids,
            availability_calendar_ids: availability,
        }];
        payload
    };
    // An uninitialized destination row takes the imported choices.
    let database = Database::open_memory();
    database.adopt_calendar_account("cal@example.com").unwrap();
    apply_import(
        &database,
        payload_with(
            Some(vec!["imported".to_string()]),
            Some(vec!["imported-avail".to_string()]),
        ),
    )
    .unwrap();
    assert_eq!(
        database.calendar_selection("cal@example.com").unwrap(),
        Some(vec!["imported".to_string()])
    );
    assert_eq!(
        database
            .availability_calendar_selection("cal@example.com")
            .unwrap(),
        Some(vec!["imported-avail".to_string()])
    );

    // An already-initialized row keeps its own choices, even an
    // explicit empty selection.
    let database = Database::open_memory();
    database.adopt_calendar_account("cal@example.com").unwrap();
    database
        .set_calendar_selection("cal@example.com", &[])
        .unwrap();
    apply_import(
        &database,
        payload_with(
            Some(vec!["imported".to_string()]),
            Some(vec!["imported-avail".to_string()]),
        ),
    )
    .unwrap();
    assert_eq!(
        database.calendar_selection("cal@example.com").unwrap(),
        Some(vec![])
    );
    assert_eq!(
        database
            .availability_calendar_selection("cal@example.com")
            .unwrap(),
        None
    );

    // Absent ids in the file write nothing.
    let database = Database::open_memory();
    database.adopt_calendar_account("cal@example.com").unwrap();
    apply_import(&database, payload_with(None, None)).unwrap();
    assert_eq!(
        database.calendar_selection("cal@example.com").unwrap(),
        None
    );
    assert_eq!(
        database
            .availability_calendar_selection("cal@example.com")
            .unwrap(),
        None
    );
}

#[test]
fn calendar_accounts_round_trip_through_export_and_import() {
    let source = Database::open_memory();
    source.adopt_calendar_account("cal@example.com").unwrap();
    source
        .set_calendar_selection("cal@example.com", &["b".into(), "a".into()])
        .unwrap();
    source
        .set_availability_calendar_selection("cal@example.com", &["a".into()])
        .unwrap();
    source.adopt_calendar_account("bare@example.com").unwrap();
    let payload = build_export_payload(&source, current_fixture_payload().preferences).unwrap();
    assert_eq!(payload.calendar_accounts.len(), 2);
    let serialized = serde_json::to_value(&payload).unwrap();
    let entries = serialized["calendarAccounts"].to_string();
    assert!(
        !entries.contains("oauth"),
        "no OAuth client or credential may be exported: {entries}"
    );
    assert!(
        serialized["calendarAccounts"][1]
            .get("calendarIds")
            .is_none(),
        "an uninitialized account exports no selection: {entries}"
    );

    let destination = Database::open_memory();
    let result = apply_import(&destination, serde_json::from_value(serialized).unwrap()).unwrap();
    assert_eq!(result.calendar_account_count, 2);
    let cal = destination
        .get_calendar_account("cal@example.com")
        .unwrap()
        .unwrap();
    assert_eq!(cal.status, "needs_reauth");
    assert_eq!(cal.provider, "google");
    assert_eq!(
        destination.calendar_selection("cal@example.com").unwrap(),
        Some(vec!["a".to_string(), "b".to_string()])
    );
    assert_eq!(
        destination
            .availability_calendar_selection("cal@example.com")
            .unwrap(),
        Some(vec!["a".to_string()])
    );
    assert_eq!(
        destination.calendar_selection("bare@example.com").unwrap(),
        None
    );
    assert_eq!(
        destination
            .availability_calendar_selection("bare@example.com")
            .unwrap(),
        None
    );
}

#[test]
fn microsoft_and_google_calendar_accounts_round_trip_through_export_and_import() {
    let source = Database::open_memory();
    source
        .adopt_calendar_account_with_provider(
            "gcal@example.com",
            crate::models::CalendarProviderKind::Google,
            Some("google-client"),
        )
        .unwrap();
    source
        .adopt_calendar_account_with_provider(
            "mcal@example.com",
            crate::models::CalendarProviderKind::Microsoft,
            Some("microsoft-client"),
        )
        .unwrap();
    source
        .set_calendar_selection("mcal@example.com", &["AAMkPrimary".into()])
        .unwrap();
    let payload = build_export_payload(&source, current_fixture_payload().preferences).unwrap();
    let serialized = serde_json::to_value(&payload).unwrap();
    let entries = &serialized["calendarAccounts"];
    assert_eq!(entries[0]["provider"], "google");
    assert_eq!(entries[1]["provider"], "microsoft");
    assert!(
        entries[0].get("oauthClientId").is_none() && entries[1].get("oauthClientId").is_none(),
        "no OAuth client binding may be exported: {entries}"
    );

    let destination = Database::open_memory();
    let result = apply_import(&destination, serde_json::from_value(serialized).unwrap()).unwrap();
    assert_eq!(result.calendar_account_count, 2);
    let microsoft = destination
        .get_calendar_account("mcal@example.com")
        .unwrap()
        .unwrap();
    assert_eq!(microsoft.provider, "microsoft");
    assert_eq!(microsoft.status, "needs_reauth");
    assert_eq!(microsoft.oauth_client_id, None);
    assert_eq!(
        destination.calendar_selection("mcal@example.com").unwrap(),
        Some(vec!["AAMkPrimary".to_string()])
    );
    let google = destination
        .get_calendar_account("gcal@example.com")
        .unwrap()
        .unwrap();
    assert_eq!(google.provider, "google");
    assert_eq!(google.status, "needs_reauth");
    assert_eq!(google.oauth_client_id, None);
}

#[test]
fn an_export_with_no_calendar_accounts_leaves_the_field_out_for_earlier_versions() {
    let database = Database::open_memory();
    database.adopt_account("current@example.com").unwrap();
    let payload = build_export_payload(&database, current_fixture_payload().preferences).unwrap();
    assert!(payload.calendar_accounts.is_empty());
    assert!(serde_json::to_value(&payload)
        .unwrap()
        .get("calendarAccounts")
        .is_none());
}

#[test]
fn transfer_rejects_invalid_calendar_accounts() {
    let mutations: [fn(&mut TransferPayload); 11] = [
        |p| p.calendar_accounts[0].email = String::new(),
        |p| p.calendar_accounts[0].email = "no-at-sign".into(),
        |p| p.calendar_accounts[0].email = " padded@example.com".into(),
        |p| p.calendar_accounts[0].email = format!("{}@example.com", "a".repeat(320)),
        |p| p.calendar_accounts[1].email = "CURRENT@example.com".into(),
        |p| p.calendar_accounts[0].provider = "exchange".into(),
        |p| p.calendar_accounts[0].provider = "Microsoft".into(),
        |p| p.calendar_accounts[0].provider = String::new(),
        |p| p.calendar_accounts[0].calendar_ids = Some(vec!["dup".into(), "dup".into()]),
        |p| p.calendar_accounts[0].availability_calendar_ids = Some(vec![String::new()]),
        |p| {
            p.calendar_accounts[0].calendar_ids = Some(vec!["x".repeat(MAX_CALENDAR_ID_LENGTH + 1)])
        },
    ];
    for (index, mutate) in mutations.iter().enumerate() {
        let mut payload = current_fixture_payload();
        mutate(&mut payload);
        assert!(
            payload.validate().is_err(),
            "mutation {index} should be rejected"
        );
    }
    // The OAuth client choice is device-local setup, never part of the
    // format: a file carrying it is refused outright.
    let mut unknown = serde_json::to_value(current_fixture_payload()).unwrap();
    unknown["calendarAccounts"][0]["oauthClientId"] = serde_json::json!("client-1");
    assert!(serde_json::from_value::<TransferPayload>(unknown).is_err());
}

#[test]
fn blocked_senders_round_trip_beside_mutes_and_replace_the_local_ones() {
    let source = Database::open_memory();
    source.adopt_account("current@example.com").unwrap();
    source
        .mute_sender("current@example.com", "address", "news@launch.example", &[])
        .unwrap();
    let block = block_by_marking_spam(&source, "current@example.com", "prize@lottery.example");
    let payload = build_export_payload(&source, current_fixture_payload().preferences).unwrap();
    let serialized = serde_json::to_value(&payload).unwrap();
    assert_eq!(serialized["senderRules"].as_array().unwrap().len(), 1);
    assert_eq!(serialized["senderRules"][0]["action"], "mute");
    assert_eq!(
        serialized["blockedSenders"][0]["address"],
        "prize@lottery.example"
    );

    let destination = Database::open_memory();
    destination.adopt_account("current@example.com").unwrap();
    block_by_marking_spam(&destination, "current@example.com", "stale@spam.example");
    let decoded: TransferPayload = serde_json::from_value(serialized).unwrap();
    apply_import(&destination, decoded).unwrap();
    let imported = destination
        .list_sender_rules()
        .unwrap()
        .into_iter()
        .filter(|rule| rule.action == "block")
        .collect::<Vec<_>>();
    assert_eq!(imported.len(), 1);
    assert_eq!(
        (
            imported[0].id.as_str(),
            imported[0].match_value.as_str(),
            imported[0].created_at.as_str()
        ),
        (
            block.id.as_str(),
            "prize@lottery.example",
            block.created_at.as_str()
        )
    );

    // The fixture's block keeps when its sender last wrote.
    apply_import(&destination, current_fixture_payload()).unwrap();
    let fixture = destination
        .list_sender_rules()
        .unwrap()
        .into_iter()
        .find(|rule| rule.action == "block")
        .unwrap();
    assert_eq!(
        fixture.last_matched_at.as_deref(),
        Some("2026-10-02T08:00:00Z")
    );
}

#[test]
fn an_export_with_nothing_blocked_leaves_the_field_out_for_earlier_versions() {
    let database = Database::open_memory();
    database.adopt_account("current@example.com").unwrap();
    database
        .mute_sender("current@example.com", "address", "news@launch.example", &[])
        .unwrap();
    let payload = build_export_payload(&database, current_fixture_payload().preferences).unwrap();
    let serialized = serde_json::to_value(&payload).unwrap();
    assert!(serialized.get("blockedSenders").is_none());
    assert_eq!(serialized["senderRules"][0]["action"], "mute");
}

#[test]
fn transfer_rejects_invalid_blocked_senders() {
    let mutations: [fn(&mut TransferPayload); 8] = [
        |p| p.blocked_senders.as_mut().unwrap()[0].id = String::new(),
        |p| p.blocked_senders.as_mut().unwrap()[0].id = "rule-current".into(),
        |p| p.blocked_senders.as_mut().unwrap()[0].account_id = "stranger@example.net".into(),
        |p| p.blocked_senders.as_mut().unwrap()[0].address = "lottery.example".into(),
        |p| p.blocked_senders.as_mut().unwrap()[0].created_at = "yesterday".into(),
        |p| p.blocked_senders.as_mut().unwrap()[0].last_matched_at = Some("soon".into()),
        |p| {
            let mut copy = p.blocked_senders.as_ref().unwrap()[0].clone();
            copy.id = "block-copy".into();
            copy.address = "PRIZE@lottery.example".into();
            p.blocked_senders.as_mut().unwrap().push(copy);
        },
        |p| {
            let template = p.blocked_senders.as_ref().unwrap()[0].clone();
            let blocks = (0..=crate::db::sender_rules::MAX_BLOCKED_SENDERS)
                .map(|index| TransferBlockedSender {
                    id: format!("block-{index}"),
                    address: format!("sender{index}@spam.example"),
                    ..template.clone()
                })
                .collect();
            p.blocked_senders = Some(blocks);
        },
    ];
    for (index, mutate) in mutations.iter().enumerate() {
        let mut payload = current_fixture_payload();
        mutate(&mut payload);
        assert!(
            payload.validate().is_err(),
            "mutation {index} should be rejected"
        );
    }
    // Exactly the per-account limit is fine.
    let mut full = current_fixture_payload();
    let template = full.blocked_senders.as_ref().unwrap()[0].clone();
    full.blocked_senders = Some(
        (0..crate::db::sender_rules::MAX_BLOCKED_SENDERS)
            .map(|index| TransferBlockedSender {
                id: format!("block-{index}"),
                address: format!("sender{index}@spam.example"),
                ..template.clone()
            })
            .collect(),
    );
    full.validate().unwrap();
    let mut unknown = serde_json::to_value(current_fixture_payload()).unwrap();
    unknown["blockedSenders"][0]["action"] = serde_json::json!("mute");
    assert!(serde_json::from_value::<TransferPayload>(unknown).is_err());
}

#[test]
fn importing_sender_rules_replaces_the_local_ones() {
    let database = Database::open_memory();
    database.adopt_account("current@example.com").unwrap();
    database
        .mute_sender("current@example.com", "domain", "local.example", &[])
        .unwrap();
    apply_import(&database, current_fixture_payload()).unwrap();
    let values = database
        .list_sender_rules()
        .unwrap()
        .into_iter()
        .map(|rule| (rule.action, rule.match_value))
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        vec![
            ("mute".to_string(), "news@launch.example".to_string()),
            ("block".to_string(), "prize@lottery.example".to_string()),
        ]
    );
    let mut empty = current_fixture_payload();
    empty.sender_rules = Some(Vec::new());
    empty.blocked_senders = Some(Vec::new());
    apply_import(&database, empty).unwrap();
    assert!(database.list_sender_rules().unwrap().is_empty());
}

#[test]
fn transfer_rejects_invalid_sender_rules() {
    let mutations: [fn(&mut TransferPayload); 7] = [
        |p| p.sender_rules.as_mut().unwrap()[0].id = String::new(),
        |p| p.sender_rules.as_mut().unwrap()[0].account_id = "stranger@example.net".into(),
        |p| p.sender_rules.as_mut().unwrap()[0].match_kind = "pattern".into(),
        |p| p.sender_rules.as_mut().unwrap()[0].match_value = "not an address".into(),
        |p| p.sender_rules.as_mut().unwrap()[0].action = "delete".into(),
        |p| p.sender_rules.as_mut().unwrap()[0].created_at = "yesterday".into(),
        |p| {
            let copy = p.sender_rules.as_ref().unwrap()[0].clone();
            p.sender_rules.as_mut().unwrap().push(copy);
        },
    ];
    for (index, mutate) in mutations.iter().enumerate() {
        let mut payload = current_fixture_payload();
        mutate(&mut payload);
        assert!(
            payload.validate().is_err(),
            "mutation {index} should be rejected"
        );
    }
    let mut domain = current_fixture_payload();
    let rule = &mut domain.sender_rules.as_mut().unwrap()[0];
    (rule.match_kind, rule.match_value) = ("domain".into(), "launch.example".into());
    domain.validate().unwrap();
    let mut unknown = serde_json::to_value(current_fixture_payload()).unwrap();
    unknown["senderRules"][0]["color"] = serde_json::json!("red");
    assert!(serde_json::from_value::<TransferPayload>(unknown).is_err());
}

#[test]
fn frozen_pre_nickname_v5_export_imports_with_no_nicknames() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/settings-transfer/v5-0.101.threestrands-settings"
    );
    assert_eq!(envelope_version(bytes), VERSION);
    let (database, result) = import_fixture(bytes);
    assert_eq!(result.account_count, 3);
    assert!(database
        .list_accounts()
        .unwrap()
        .iter()
        .all(|account| account.nickname.is_none()));
    assert_eq!(
        database
            .get_account("current@example.com")
            .unwrap()
            .unwrap()
            .display_name
            .as_deref(),
        Some("Current")
    );
    assert!(database
        .imap_account_settings("me@proton.me")
        .unwrap()
        .is_some());
}

#[test]
fn account_nicknames_round_trip_and_reject_invalid_transfer_values() {
    let mut payload = current_fixture_payload();
    for length in [199, 200] {
        payload.accounts[0].nickname = Some("é".repeat(length));
        payload.validate().unwrap();
    }
    let plaintext = serde_json::to_vec(&payload).unwrap();
    let sealed = seal(
        &plaintext,
        fixtures::PASSWORD,
        &fixtures::V5_CURRENT_SALT,
        &fixtures::V5_CURRENT_NONCE,
    )
    .unwrap();
    let database = Database::open_memory();
    apply_import(&database, decrypt(&sealed, fixtures::PASSWORD).unwrap()).unwrap();
    assert_eq!(
        database
            .get_account("current@example.com")
            .unwrap()
            .unwrap()
            .nickname,
        payload.accounts[0].nickname
    );
    for invalid in ["é".repeat(201), "Work\nPersonal".into(), "   ".into()] {
        payload.accounts[0].nickname = Some(invalid);
        assert!(payload.validate().is_err());
    }
}

/// Fails whenever this build's export bytes drift from the checked-in
/// current fixture. That is intended: any change to the export shape
/// must be deliberate. Before regenerating, copy the existing
/// `v5-current.threestrands-settings` to a new frozen file (for example
/// `v5-<release>.threestrands-settings`) with its own import test, so the
/// preceding schema keeps regression coverage as AGENTS.md requires.
#[test]
fn this_build_still_exports_the_current_fixture_bytes() {
    assert!(
            seal_current_fixture() == fixtures::V5_CURRENT,
            "the export shape changed; freeze the old v5-current fixture, then run \
             `cargo test --lib transfer::tests::regenerate_current_settings_transfer_fixture -- --ignored`"
        );
}

#[test]
fn caching_labels_does_not_change_the_export_payload_shape() {
    // The run 2b-1 label-catalog cache is LOCAL state that must never
    // reach the settings export. Build the export payload from a database,
    // then cache a catalog and rebuild: the payload must be identical in
    // shape (every field but the wall-clock `exported_at`), proving the
    // export reads nothing from `account_labels`.
    let database = Database::open_memory();
    database.adopt_account("current@example.com").unwrap();
    let preferences = current_fixture_payload().preferences;

    let before = build_export_payload(&database, preferences.clone()).unwrap();

    // Cache a non-trivial catalog for the account.
    database
        .replace_account_labels(
            "current@example.com",
            &[
                crate::models::Label {
                    id: "Label_18".into(),
                    name: "Work".into(),
                    kind: "user".into(),
                },
                crate::models::Label {
                    id: "lf:Clients/Acme".into(),
                    name: "Clients/Acme".into(),
                    kind: "user".into(),
                },
            ],
        )
        .unwrap();

    let after = build_export_payload(&database, preferences).unwrap();

    // Compare by serialized shape, normalizing only the timestamp.
    let normalize = |payload: &TransferPayload| {
        let mut value = serde_json::to_value(payload).unwrap();
        value["exportedAt"] = serde_json::Value::Null;
        value
    };
    assert_eq!(
        normalize(&before),
        normalize(&after),
        "cached labels must not leak into the settings export"
    );
}

#[test]
fn inbox_assistants_and_proposals_stay_out_of_settings_transfer() {
    let db = Database::open_memory();
    db.adopt_account("current@example.com").unwrap();
    let prefs = current_fixture_payload().preferences;
    let before = build_export_payload(&db, prefs.clone()).unwrap();
    db.set_inbox_agent_runner_enabled(false, 0).unwrap();
    db.update_inbox_agent_config(
        &crate::agents::UpdateInboxAgentConfig {
            agent_id: crate::agents::AgentId::StaleReads,
            enabled: true,
            age_days: 10,
            max_threads_per_run: 5,
            include_starred: true,
            account_id: Some("current@example.com".into()),
            schedule_hours: Some(24),
        },
        0,
    )
    .unwrap();
    let after = build_export_payload(&db, prefs).unwrap();
    let normalized = |p: TransferPayload| {
        let mut v = serde_json::to_value(p).unwrap();
        v["exportedAt"] = serde_json::Value::Null;
        v
    };
    assert_eq!(normalized(before), normalized(after));
}

/// Regenerates only `v5-current`. Run deliberately, after freezing the
/// previous file (see `this_build_still_exports_the_current_fixture_bytes`):
/// `cargo test --lib transfer::tests::regenerate_current_settings_transfer_fixture -- --ignored`.
/// The older fixtures have no regenerate helper by design.
#[test]
#[ignore]
fn regenerate_current_settings_transfer_fixture() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(fixtures::V5_CURRENT_PATH);
    std::fs::write(path, seal_current_fixture()).unwrap();
}

#[test]
fn frozen_fixtures_reject_the_wrong_password() {
    for fixture in [
        fixtures::V1_INITIAL,
        fixtures::V2_FINAL,
        fixtures::V4_CURRENT,
    ] {
        assert_eq!(
            decrypt(fixture, "not the fixture password").unwrap_err(),
            "The password is incorrect or the settings export is damaged"
        );
    }
}

#[test]
fn an_envelope_from_a_future_format_version_is_rejected() {
    let mut envelope: serde_json::Value = serde_json::from_slice(fixtures::V4_CURRENT).unwrap();
    envelope["version"] = serde_json::json!(VERSION + 1);
    let future = serde_json::to_vec_pretty(&envelope).unwrap();
    assert_eq!(
        decrypt(&future, fixtures::PASSWORD).unwrap_err(),
        "This ThreeStrands settings export uses an unsupported format"
    );

    envelope["version"] = serde_json::json!(0);
    assert_eq!(
        decrypt(&serde_json::to_vec(&envelope).unwrap(), fixtures::PASSWORD).unwrap_err(),
        "This ThreeStrands settings export uses an unsupported format"
    );
}

#[test]
fn a_future_payload_version_inside_a_current_envelope_is_rejected_on_import() {
    let mut plaintext = serde_json::to_value(current_fixture_payload()).unwrap();
    plaintext["version"] = serde_json::json!(VERSION + 1);
    let sealed = seal(
        &serde_json::to_vec(&plaintext).unwrap(),
        fixtures::PASSWORD,
        &fixtures::V4_CURRENT_SALT,
        &fixtures::V4_CURRENT_NONCE,
    )
    .unwrap();
    let payload = decrypt(&sealed, fixtures::PASSWORD).unwrap();
    let database = Database::open_memory();
    assert_eq!(
        apply_import(&database, payload).unwrap_err(),
        format!("Unsupported transfer version {}", VERSION + 1)
    );
    assert!(
        database.list_accounts().unwrap().is_empty(),
        "a rejected import must not write"
    );
}

/// Keys of a JSON object tree as dotted paths, e.g. `aiFeatures.summarize`.
/// Arrays contribute the keys of their first element under `path[]`.
fn key_paths(
    value: &serde_json::Value,
    prefix: &str,
    out: &mut std::collections::BTreeSet<String>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                out.insert(path.clone());
                key_paths(child, &path, out);
            }
        }
        serde_json::Value::Array(items) => {
            if let Some(first) = items.first() {
                key_paths(first, &format!("{prefix}[]"), out);
            }
        }
        _ => {}
    }
}

/// The export carries no credentials only because no struct field holds
/// one. This keeps it that way: a key whose name looks like a secret must
/// be added to the allow-list below, by exact path, with a reason.
#[test]
fn no_export_key_path_names_a_secret() {
    // Exact paths that match the pattern and are not secrets. Empty today.
    const ALLOWED: &[(&str, &str)] = &[];
    let is_secret_name = |path: &str| {
        let lower = path.to_ascii_lowercase();
        ["password", "secret", "token", "apikey", "api_key"]
            .iter()
            .any(|needle| lower.contains(needle))
    };
    // `key_paths` reads only the first element of an array, and an
    // optional key (an IMAP account's settings) may be absent from it, so
    // feed it every element.
    fn every_path(
        value: &serde_json::Value,
        prefix: &str,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    every_path(child, &path, out);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    key_paths(item, &format!("{prefix}[]"), out);
                    every_path(item, &format!("{prefix}[]"), out);
                }
            }
            _ => {}
        }
    }
    // Fully populated exports, so optional keys appear in the paths.
    let mut paths = std::collections::BTreeSet::new();
    for export in [
        current_fixture_payload(),
        payload(),
        decrypt(fixtures::V5_CURRENT, fixtures::PASSWORD).unwrap(),
    ] {
        let value = serde_json::to_value(export).unwrap();
        key_paths(&value, "", &mut paths);
        every_path(&value, "", &mut paths);
    }
    assert!(
        paths.contains("preferences.aiProvider")
            && paths.contains("accounts[].imap.imapHost")
            && paths.contains("accounts[].imap.pinnedFingerprints"),
        "the paths cover preferences and IMAP settings: {paths:?}"
    );
    let offenders: Vec<&String> = paths
        .iter()
        .filter(|path| is_secret_name(path))
        .filter(|path| !ALLOWED.iter().any(|(allowed, _)| allowed == path))
        .collect();
    assert!(
        offenders.is_empty(),
        "export keys that look like secrets: {offenders:?}"
    );
    assert!(is_secret_name("accounts[].imap.appPassword"));
    assert!(is_secret_name("preferences.openaiApiKey"));
    assert!(is_secret_name("oauth_Token"));
    assert!(is_secret_name("clientSecret"));
}

#[test]
fn an_export_without_minimum_notice_defaults_to_an_hour_and_bounds_apply() {
    let mut serialized = serde_json::to_value(current_fixture_payload().preferences).unwrap();
    serialized["availabilityPreferences"]
        .as_object_mut()
        .unwrap()
        .remove("minimumNoticeMinutes");
    let restored: TransferPreferences = serde_json::from_value(serialized.clone()).unwrap();
    restored.validate().unwrap();
    assert_eq!(
        restored.availability_preferences.minimum_notice_minutes,
        crate::models::DEFAULT_MINIMUM_NOTICE_MINUTES
    );
    // A newer export carries the field, and the limit is enforced here.
    serialized["availabilityPreferences"]["minimumNoticeMinutes"] = serde_json::json!(120);
    let restored: TransferPreferences = serde_json::from_value(serialized.clone()).unwrap();
    restored.validate().unwrap();
    assert_eq!(
        restored.availability_preferences.minimum_notice_minutes,
        120
    );
    serialized["availabilityPreferences"]["minimumNoticeMinutes"] =
        serde_json::json!(crate::availability::MAX_MINIMUM_NOTICE_MINUTES + 1);
    let restored: TransferPreferences = serde_json::from_value(serialized).unwrap();
    assert!(restored.validate().is_err());
}

#[test]
fn an_export_without_break_or_daily_limit_defaults_to_zero_and_bounds_apply() {
    let mut serialized = serde_json::to_value(current_fixture_payload().preferences).unwrap();
    let availability = serialized["availabilityPreferences"]
        .as_object_mut()
        .unwrap();
    availability.remove("meetingBreakMinutes");
    availability.remove("maxMeetingsPerDay");
    let restored: TransferPreferences = serde_json::from_value(serialized.clone()).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.availability_preferences.meeting_break_minutes, 0);
    assert_eq!(restored.availability_preferences.max_meetings_per_day, 0);
    // A newer export carries the fields, and the limits are enforced here.
    serialized["availabilityPreferences"]["meetingBreakMinutes"] = serde_json::json!(15);
    serialized["availabilityPreferences"]["maxMeetingsPerDay"] = serde_json::json!(3);
    let restored: TransferPreferences = serde_json::from_value(serialized.clone()).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.availability_preferences.meeting_break_minutes, 15);
    assert_eq!(restored.availability_preferences.max_meetings_per_day, 3);
    serialized["availabilityPreferences"]["meetingBreakMinutes"] =
        serde_json::json!(crate::availability::MAX_MEETING_BREAK_MINUTES + 1);
    let restored: TransferPreferences = serde_json::from_value(serialized.clone()).unwrap();
    assert!(restored.validate().is_err());
    serialized["availabilityPreferences"]["meetingBreakMinutes"] = serde_json::json!(15);
    serialized["availabilityPreferences"]["maxMeetingsPerDay"] =
        serde_json::json!(crate::availability::MAX_MEETINGS_PER_DAY + 1);
    let restored: TransferPreferences = serde_json::from_value(serialized).unwrap();
    assert!(restored.validate().is_err());
}

#[test]
fn webview_preferences_fixture_matches_the_native_transfer_preferences() {
    let fixture: serde_json::Value = serde_json::from_str(fixtures::WEBVIEW_PREFERENCES).unwrap();
    // deny_unknown_fields: the webview may not send a key the native
    // side would reject, and every required native key must be present.
    let preferences: TransferPreferences = serde_json::from_value(fixture.clone()).unwrap();
    preferences.validate().unwrap();

    let mut sent = std::collections::BTreeSet::new();
    key_paths(&fixture, "", &mut sent);
    let mut native = std::collections::BTreeSet::new();
    key_paths(
        &serde_json::to_value(&preferences).unwrap(),
        "",
        &mut native,
    );
    // `classify` is the one native-only key: kept for version 1
    // compatibility, no longer read or written by the webview.
    native.remove("aiFeatures.classify");
    assert_eq!(
        sent, native,
        "a native transfer preference is missing from the webview export (or vice versa)"
    );
}

#[test]
fn imap_attachment_download_mode_transfer_compatibility_and_round_trip() {
    use crate::provider::imap::AttachmentDownloadMode;

    let mut payload = current_fixture_payload();
    let imap_account = payload
        .accounts
        .iter_mut()
        .find(|account| account.email == "me@proton.me")
        .unwrap();
    imap_account.imap.as_mut().unwrap().attachment_download_mode =
        AttachmentDownloadMode::Automatic;

    // Automatic mode is omitted from serialized exports for compatibility with earlier builds.
    let mut exported = serde_json::to_value(&payload).unwrap();
    let imap_json = exported["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["email"] == "me@proton.me")
        .unwrap()["imap"]
        .as_object()
        .unwrap();
    assert!(
        !imap_json.contains_key("attachmentDownloadMode"),
        "default Automatic mode must be omitted from transfer export"
    );

    // Preceding v5 export without attachmentDownloadMode imports as Automatic.
    let decoded: TransferPayload = serde_json::from_value(exported.clone()).unwrap();
    let decoded_mode = decoded
        .accounts
        .iter()
        .find(|account| account.email == "me@proton.me")
        .unwrap()
        .imap
        .as_ref()
        .unwrap()
        .attachment_download_mode;
    assert_eq!(decoded_mode, AttachmentDownloadMode::Automatic);

    // All and OnDemand serialize explicitly and round-trip through export/import.
    for (mode, wire) in [
        (AttachmentDownloadMode::All, "all"),
        (AttachmentDownloadMode::OnDemand, "on_demand"),
    ] {
        let idx = exported["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .position(|account| account["email"] == "me@proton.me")
            .unwrap();
        exported["accounts"][idx]["imap"]["attachmentDownloadMode"] = serde_json::json!(wire);
        let parsed: TransferPayload = serde_json::from_value(exported.clone()).unwrap();
        parsed.validate().unwrap();
        let parsed_mode = parsed.accounts[idx]
            .imap
            .as_ref()
            .unwrap()
            .attachment_download_mode;
        assert_eq!(parsed_mode, mode);
    }
}
