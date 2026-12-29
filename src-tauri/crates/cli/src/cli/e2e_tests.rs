//! End-to-end integration tests for the JSON CLI and reactive NDJSON
//! event stream against a real headless [`CoreRuntime`] daemon over a
//! Unix domain socket.

#![cfg(unix)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::cli::run_cli_request_with_token;
use crate::core_runtime::{CoreRuntime, CoreRuntimeOptions, RuntimeMode};
use crate::db::mcp::McpAccessLevel;
use crate::profiles::ActiveProfile;
use crate::runtime_events::{emit_event, AppEventSink, BroadcastEventSink};
use crate::sync::MailChanged;

fn short_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    PathBuf::from(format!("/tmp/{prefix}-{}-{nanos}", std::process::id()))
}

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|v| (*v).to_string()).collect()
}

fn run_cli(
    base: &std::path::Path,
    profile_dir: &str,
    token: &str,
    extra: &[&str],
) -> (Option<i32>, String, String) {
    let mut args = vec!["threestrands".to_string()];
    args.push("--profile-dir".to_string());
    args.push(profile_dir.to_string());
    args.extend(extra.iter().map(|v| (*v).to_string()));
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_cli_request_with_token(&args, base, Some(token.to_string()), &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn end_to_end_daemon_cli_and_events_round_trip() {
    let base = short_dir("tse2e-b");
    let data_dir = short_dir("tse2e-p");
    std::fs::create_dir_all(&data_dir).unwrap();
    let profile = ActiveProfile {
        id: "cli-e2e".to_string(),
        name: "CLI E2E".to_string(),
        base_data_dir: data_dir.clone(),
        data_dir: data_dir.clone(),
        keychain_scope: crate::keychain::KeychainScope::Default,
        is_default_storage: false,
        is_custom_dir: true,
    };
    let sink = Arc::new(BroadcastEventSink::new());
    let events: Arc<dyn AppEventSink> = sink.clone();
    let runtime = CoreRuntime::start(
        profile,
        events.clone(),
        CoreRuntimeOptions {
            mode: RuntimeMode::Daemon,
            auto_start_mcp: true,
            initial_foreground: false,
        },
    )
    .unwrap();
    assert!(runtime.start_mcp_host(None).await.unwrap());

    // Seed one visible account, one hidden account, and one thread.
    runtime.database.adopt_account("you@example.com").unwrap();
    runtime
        .database
        .adopt_account("hidden@example.com")
        .unwrap();
    let msgs = vec![crate::db::test_support::message(
        "e2e-m1",
        "e2e-t1",
        "2026-12-20T12:00:00Z",
        "hello from daemon",
    )];
    runtime
        .database
        .upsert_thread("you@example.com", &msgs)
        .unwrap();
    let thread_id = "you@example.com:e2e-t1";

    let visible: BTreeSet<String> = ["you@example.com".to_string()].into_iter().collect();
    let ro_tok = runtime
        .database
        .create_mcp_token("e2e-ro", McpAccessLevel::ReadOnly, Some(&visible))
        .unwrap();
    let org_tok = runtime
        .database
        .create_mcp_token("e2e-org", McpAccessLevel::ReadOrganize, Some(&visible))
        .unwrap();

    let dir_str = data_dir.to_string_lossy().into_owned();
    let base_c = base.clone();
    let dir_c = dir_str.clone();
    let ro_secret = ro_tok.raw_token.clone();
    let org_secret = org_tok.raw_token.clone();

    let staged_proposal_id = tokio::task::spawn_blocking(move || {
        // status --json
        let (code, out, err) = run_cli(&base_c, &dir_c, &ro_secret, &["status", "--json"]);
        assert_eq!(code, Some(0), "status stderr: {err}");
        let status: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(status["toolCount"], 55);
        assert_eq!(status["tokenLabel"], "e2e-ro");
        assert_eq!(status["accessLevel"], "read_only");

        // accounts --json hides hidden@example.com
        let (code, out, err) = run_cli(&base_c, &dir_c, &ro_secret, &["accounts", "--json"]);
        assert_eq!(code, Some(0), "accounts stderr: {err}");
        assert!(out.contains("you@example.com"), "{out}");
        assert!(!out.contains("hidden@example.com"), "{out}");

        // mail list --json
        let (code, out, err) = run_cli(&base_c, &dir_c, &ro_secret, &["mail", "list", "--json"]);
        assert_eq!(code, Some(0), "mail list stderr: {err}");
        assert!(out.contains("e2e-t1"), "{out}");

        // mail archive refused on read_only token, succeeds on read_organize
        let (code, _, err) = run_cli(
            &base_c,
            &dir_c,
            &ro_secret,
            &["mail", "archive", thread_id, "--json"],
        );
        assert_eq!(code, Some(1), "read_only archive must refuse: {err}");
        let (code, _, err) = run_cli(
            &base_c,
            &dir_c,
            &org_secret,
            &["mail", "archive", thread_id, "--json"],
        );
        assert_eq!(code, Some(0), "read_organize archive failed: {err}");

        // drafts create -> drafts send --stage -> proposals list -> proposals cancel
        let (code, out, err) = run_cli(
            &base_c,
            &dir_c,
            &org_secret,
            &[
                "drafts",
                "create",
                "--account",
                "you@example.com",
                "--to",
                "alex@example.com",
                "--subject",
                "CLI Draft",
                "--body",
                "Hello from CLI",
                "--json",
            ],
        );
        assert_eq!(code, Some(0), "drafts create stderr: {err}");
        let draft: Value = serde_json::from_str(&out).unwrap();
        let draft_id = draft["draft"]["id"].as_str().unwrap().to_string();
        let rev = draft["draft"]["revision"].as_i64().unwrap().to_string();

        let (code, out, err) = run_cli(
            &base_c,
            &dir_c,
            &org_secret,
            &[
                "drafts",
                "send",
                &draft_id,
                "--expected-revision",
                &rev,
                "--stage",
                "--reason",
                "Stage from CLI E2E",
                "--json",
            ],
        );
        assert_eq!(code, Some(0), "drafts send --stage stderr: {err}");
        let staged: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(staged["status"], "staged_for_review", "{staged}");
        let proposal_id = staged["proposalId"].as_str().unwrap().to_string();

        let (code, out, err) = run_cli(
            &base_c,
            &dir_c,
            &org_secret,
            &["proposals", "list", "--source", "mcp", "--json"],
        );
        assert_eq!(code, Some(0), "proposals list stderr: {err}");
        assert!(out.contains(&proposal_id), "{out}");

        let (code, out, err) = run_cli(
            &base_c,
            &dir_c,
            &org_secret,
            &["proposals", "cancel", &proposal_id, "--json"],
        );
        assert_eq!(code, Some(0), "proposals cancel stderr: {err}");
        let canceled: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(canceled["state"], "canceled", "{canceled}");

        // tasks create + notes create
        let (code, _, err) = run_cli(
            &base_c,
            &dir_c,
            &org_secret,
            &[
                "tasks",
                "create",
                "CLI follow-up",
                "--account",
                "you@example.com",
                "--json",
            ],
        );
        assert_eq!(code, Some(0), "tasks create stderr: {err}");

        let (code, _, err) = run_cli(
            &base_c,
            &dir_c,
            &org_secret,
            &["notes", "create", "CLI note", "--body", "hi", "--json"],
        );
        assert_eq!(code, Some(0), "notes create stderr: {err}");

        // tool list / schema / call
        let (code, out, err) = run_cli(&base_c, &dir_c, &ro_secret, &["tool", "list", "--json"]);
        assert_eq!(code, Some(0), "tool list stderr: {err}");
        let tools_val: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(tools_val["tools"].as_array().unwrap().len(), 55);

        let (code, out, err) = run_cli(
            &base_c,
            &dir_c,
            &ro_secret,
            &["tool", "schema", "get_proposal", "--json"],
        );
        assert_eq!(code, Some(0), "tool schema stderr: {err}");
        let schema_val: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(schema_val["name"], "get_proposal");

        let (code, out, err) = run_cli(
            &base_c,
            &dir_c,
            &ro_secret,
            &["tool", "call", "list_accounts", "--json"],
        );
        assert_eq!(code, Some(0), "tool call stderr: {err}");
        assert!(out.contains("you@example.com"), "{out}");

        // --compact implies single-line JSON output
        let (code, out, err) = run_cli(&base_c, &dir_c, &ro_secret, &["status", "--compact"]);
        assert_eq!(code, Some(0), "status --compact stderr: {err}");
        assert_eq!(out.trim().lines().count(), 1, "{out}");

        // sync now --catch-up parses cleanly (may report no connected remote, that's fine)
        let args = s(&[
            "threestrands",
            "--profile-dir",
            &dir_c,
            "sync",
            "now",
            "--catch-up",
            "--json",
        ]);
        let mut sout = Vec::new();
        let mut serr = Vec::new();
        let scode =
            run_cli_request_with_token(&args, &base_c, Some(org_secret), &mut sout, &mut serr);
        assert_ne!(
            scode,
            Some(2),
            "sync now --catch-up must parse: {:?}",
            String::from_utf8_lossy(&serr)
        );

        proposal_id
    })
    .await
    .unwrap();
    assert!(!staged_proposal_id.is_empty());
    assert!(
        runtime
            .database
            .get_thread(thread_id)
            .unwrap()
            .thread
            .archived
    );

    // events --topic mail.changed --limit 1 --timeout 5 --json
    // Hidden account event must be suppressed; visible event arrives and exits 0.
    let base_ev = base.clone();
    let dir_ev = dir_str.clone();
    let ro_ev = ro_tok.raw_token.clone();
    let event_task = tokio::task::spawn_blocking(move || {
        run_cli(
            &base_ev,
            &dir_ev,
            &ro_ev,
            &[
                "events",
                "--topic",
                "mail.changed",
                "--limit",
                "1",
                "--timeout",
                "5",
                "--json",
            ],
        )
    });
    tokio::time::sleep(Duration::from_millis(120)).await;
    emit_event(
        events.as_ref(),
        "unread-counts-changed",
        &MailChanged::account_wide("hidden@example.com"),
    );
    emit_event(
        events.as_ref(),
        "unread-counts-changed",
        &MailChanged::account_wide("you@example.com"),
    );
    let (code, out, err) = event_task.await.unwrap();
    assert_eq!(code, Some(0), "events stderr: {err}");
    assert_eq!(out.trim().lines().count(), 1, "{out}");
    assert!(out.contains("you@example.com"), "{out}");
    assert!(!out.contains("hidden@example.com"), "{out}");

    // Token revocation terminates a live events stream with exit 1 (connection_closed).
    let base_rev = base.clone();
    let dir_rev = dir_str.clone();
    let ro_rev = ro_tok.raw_token.clone();
    let revoke_task = tokio::task::spawn_blocking(move || {
        run_cli(
            &base_rev,
            &dir_rev,
            &ro_rev,
            &[
                "events",
                "--topic",
                "mail.changed",
                "--timeout",
                "5",
                "--json",
            ],
        )
    });
    let mut disconnected = 0;
    for _ in 0..100 {
        disconnected = runtime.mcp_slot.disconnect_token(&ro_tok.token.id).await;
        if disconnected > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        disconnected >= 1,
        "disconnect_token must drop live events stream"
    );
    let (code, _, err) = revoke_task.await.unwrap();
    assert_eq!(code, Some(1), "revoked stream must exit 1: {err}");
    let err_json: Value = serde_json::from_str(&err).unwrap();
    assert_eq!(err_json["code"], "connection_closed", "{err_json}");

    runtime.shutdown().await;
    drop(runtime);
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&data_dir);
}
