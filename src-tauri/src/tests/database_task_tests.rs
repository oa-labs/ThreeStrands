use super::run_database_task;

#[tokio::test(flavor = "current_thread")]
async fn database_work_runs_off_the_async_worker() {
    let async_thread = std::thread::current().id();
    let database_thread = run_database_task(|| Ok::<_, String>(std::thread::current().id()))
        .await
        .unwrap();

    assert_ne!(database_thread, async_thread);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn contended_database_tasks_serialize_without_losing_updates() {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex as StdMutex};

    let counter = Arc::new(StdMutex::new(0i64));
    let thread_ids = Arc::new(StdMutex::new(HashSet::new()));
    let mut handles = Vec::new();
    for _ in 0..32 {
        let counter = counter.clone();
        let thread_ids = thread_ids.clone();
        handles.push(tokio::spawn(async move {
            for _ in 0..25 {
                let counter = counter.clone();
                let thread_ids = thread_ids.clone();
                crate::run_database_task(move || -> Result<(), String> {
                    thread_ids
                        .lock()
                        .unwrap()
                        .insert(std::thread::current().id());
                    *counter.lock().unwrap() += 1;
                    Ok(())
                })
                .await
                .unwrap();
            }
        }));
    }
    for handle in handles {
        handle.await.unwrap();
    }
    assert_eq!(*counter.lock().unwrap(), 32 * 25);
    // The blocking pool ran the work on more than one thread, never on the
    // async workers driving these tasks.
    assert!(thread_ids.lock().unwrap().len() > 1);
}

/// Tauri runs plain `#[tauri::command] fn` handlers on the main thread,
/// which also services WebView input and painting. A command that waits
/// on the shared database lock there freezes the window, so only
/// commands that must stay on the main thread (native file dialogs) or do
/// trivial in-memory work may be synchronous.
#[test]
fn only_allowlisted_commands_run_on_the_main_thread() {
    const MAIN_THREAD_COMMANDS: &[&str] = &[
        "export_settings",
        "preview_settings_import",
        "ai_api_key_configured",
        "set_ai_api_key",
        "recovery_status",
        "replicated_sync_check_recovery_phrase",
        "replicated_sync_preview_join_code",
    ];
    // Commands live in `lib.rs` and every module under `commands/`.
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![src.join("lib.rs")];
    for entry in std::fs::read_dir(src.join("commands")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    let mut synchronous = Vec::new();
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap();
        let lines: Vec<&str> = source.lines().collect();
        synchronous.extend(
            lines
                .windows(2)
                .filter(|pair| pair[0].trim() == "#[tauri::command]")
                .filter_map(|pair| {
                    let item = pair[1].trim();
                    item.strip_prefix("pub(crate) ")
                        .unwrap_or(item)
                        .strip_prefix("fn ")
                })
                .filter_map(|rest| rest.split('(').next())
                .map(str::to_string),
        );
    }

    // Every allowlisted command is synchronous, so a scan that misses
    // one has stopped seeing the command definitions at all.
    let missed: Vec<&&str> = MAIN_THREAD_COMMANDS
        .iter()
        .filter(|name| !synchronous.iter().any(|found| found == *name))
        .collect();
    assert!(
        missed.is_empty(),
        "the scan no longer finds these commands: {missed:?}"
    );

    let unexpected: Vec<&String> = synchronous
        .iter()
        .filter(|name| !MAIN_THREAD_COMMANDS.contains(&name.as_str()))
        .collect();
    assert!(
        unexpected.is_empty(),
        "make these commands async or #[tauri::command(async)]: {unexpected:?}"
    );
}
