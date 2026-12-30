//! Stage 2: organizing threads (`docs/mcp-server-design.md`, Stage 2 table).
//! Every tool here writes through the shared [`crate::services`] functions
//! the Tauri commands use, so the mutations queue, snooze validation, and
//! replicated-sync kick behave exactly as for UI writes. Spam is not
//! offered. All tools require `ReadOrganize`.

use super::OrganizeKind;
use super::{
    check_id, check_threads_visible, emit_mail_changed, fail, input_schema, mail_changed_for,
    map_db_error, ok, organize_access_ok, output_schema, parse, ToolReturn,
};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    SnoozeThreadsIn, SnoozeThreadsOut, TrashThreadsIn, TrashThreadsOut, UnsnoozeThreadsIn,
    UnsnoozeThreadsOut, UpdateThreadsIn, UpdateThreadsOut,
};
use crate::models::ThreadMutation;
use rmcp::model::{JsonObject, Tool};

// ---- definitions ----------------------------------------------------------

fn define_update_threads() -> Tool {
    define(
        "update_threads",
        "Archive or restore, mark read or unread, star or unstar, and add or remove a label on a batch of threads (at most 50). Spam is not offered.",
        input_schema::<UpdateThreadsIn>(),
        output_schema::<UpdateThreadsOut>(),
        false,
        true,
    )
}

fn define_trash_threads() -> Tool {
    define(
        "trash_threads",
        "Move a batch of threads to Trash, or restore them from Trash with `trashed: false`. The move is restorable.",
        input_schema::<TrashThreadsIn>(),
        output_schema::<TrashThreadsOut>(),
        true,
        true,
    )
}

fn define_snooze_threads() -> Tool {
    define(
        "snooze_threads",
        "Snooze a batch of threads until a future RFC 3339 time; they return to the inbox then.",
        input_schema::<SnoozeThreadsIn>(),
        output_schema::<SnoozeThreadsOut>(),
        false,
        true,
    )
}

fn define_unsnooze_threads() -> Tool {
    define(
        "unsnooze_threads",
        "Return snoozed threads to the inbox now.",
        input_schema::<UnsnoozeThreadsIn>(),
        output_schema::<UnsnoozeThreadsOut>(),
        false,
        true,
    )
}

crate::mcp_handler!(handle_update_threads, update_threads);
crate::mcp_handler!(handle_trash_threads, trash_threads);
crate::mcp_handler!(handle_snooze_threads, snooze_threads);
crate::mcp_handler!(handle_unsnooze_threads, unsnooze_threads);

pub(super) const TOOLS: &[super::ToolSpec] = &[
    crate::mcp_tool_spec!(
        "update_threads",
        define_update_threads,
        handle_update_threads
    ),
    crate::mcp_tool_spec!("trash_threads", define_trash_threads, handle_trash_threads),
    crate::mcp_tool_spec!(
        "snooze_threads",
        define_snooze_threads,
        handle_snooze_threads
    ),
    crate::mcp_tool_spec!(
        "unsnooze_threads",
        define_unsnooze_threads,
        handle_unsnooze_threads
    ),
];

fn define(
    name: &'static str,
    description: &'static str,
    input: JsonObject,
    output: JsonObject,
    destructive: bool,
    idempotent: bool,
) -> Tool {
    Tool::new(name, description, std::sync::Arc::new(input))
        .with_raw_output_schema(std::sync::Arc::new(output))
        .with_annotations(super::organize_annotations(destructive, idempotent))
}

// ---- dispatch -------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match TOOLS.iter().find(|spec| spec.name == name) {
        Some(spec) => (spec.handler)(context, arguments).await,
        None => fail(
            format!("unknown tool: {name}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

// ---- update_threads -------------------------------------------------------

async fn update_threads(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: UpdateThreadsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(message) = policy::check_thread_batch(input.thread_ids.len()) {
        return fail(message, McpActivityOutcome::Refused, None, None, None);
    }
    let affected = match check_threads_visible(context, &input.thread_ids).await {
        Ok(accounts) => accounts,
        Err(ret) => return ret,
    };
    if let Some(label) = &input.add_label_id {
        if let Err(ret) = check_id("add_label_id", label) {
            return ret;
        }
    }
    if let Some(label) = &input.remove_label_id {
        if let Err(ret) = check_id("remove_label_id", label) {
            return ret;
        }
    }
    // No Spam variant is ever built: the tool has no spam input, so a
    // client cannot reach it through this surface.
    let mut mutations = Vec::new();
    for thread_id in &input.thread_ids {
        if let Some(value) = input.archive {
            mutations.push(ThreadMutation::Archive {
                thread_id: thread_id.clone(),
                value,
            });
        }
        if let Some(value) = input.read {
            mutations.push(ThreadMutation::Read {
                thread_id: thread_id.clone(),
                value,
            });
        }
        if let Some(value) = input.starred {
            mutations.push(ThreadMutation::Star {
                thread_id: thread_id.clone(),
                value,
            });
        }
        if let Some(label_id) = &input.add_label_id {
            mutations.push(ThreadMutation::Label {
                thread_id: thread_id.clone(),
                label_id: label_id.clone(),
                value: true,
            });
        }
        if let Some(label_id) = &input.remove_label_id {
            mutations.push(ThreadMutation::Label {
                thread_id: thread_id.clone(),
                label_id: label_id.clone(),
                value: false,
            });
        }
    }
    if mutations.is_empty() {
        return fail(
            "no changes requested; set at least one of archive, read, starred, addLabelId, or removeLabelId",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    let database = context.database.clone();
    let replicated = context.replicated_sync.clone();
    let result = crate::services::mutate_threads(database, replicated, mutations, None, None).await;
    if let Err(error) = result {
        let (message, outcome) = map_db_error(error);
        return fail(message, outcome, None, None, None);
    }
    let changes = mail_changed_for(&affected, OrganizeKind::Update);
    emit_mail_changed(&context.events, &changes);
    let count = input.thread_ids.len() as i64;
    ok(
        UpdateThreadsOut {
            updated: input.thread_ids.clone(),
        },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- trash_threads --------------------------------------------------------

async fn trash_threads(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: TrashThreadsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(message) = policy::check_thread_batch(input.thread_ids.len()) {
        return fail(message, McpActivityOutcome::Refused, None, None, None);
    }
    let affected = match check_threads_visible(context, &input.thread_ids).await {
        Ok(accounts) => accounts,
        Err(ret) => return ret,
    };
    let trashed = input.trashed.unwrap_or(true);
    let mutations: Vec<ThreadMutation> = input
        .thread_ids
        .iter()
        .map(|thread_id| ThreadMutation::Trash {
            thread_id: thread_id.clone(),
            value: trashed,
        })
        .collect();
    let database = context.database.clone();
    let replicated = context.replicated_sync.clone();
    let result = crate::services::mutate_threads(database, replicated, mutations, None, None).await;
    if let Err(error) = result {
        let (message, outcome) = map_db_error(error);
        return fail(message, outcome, None, None, None);
    }
    let changes = mail_changed_for(&affected, OrganizeKind::Trash);
    emit_mail_changed(&context.events, &changes);
    let count = input.thread_ids.len() as i64;
    ok(
        TrashThreadsOut {
            trashed: input.thread_ids.clone(),
        },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- snooze_threads -------------------------------------------------------

async fn snooze_threads(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: SnoozeThreadsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(message) = policy::check_thread_batch(input.thread_ids.len()) {
        return fail(message, McpActivityOutcome::Refused, None, None, None);
    }
    let affected = match check_threads_visible(context, &input.thread_ids).await {
        Ok(accounts) => accounts,
        Err(ret) => return ret,
    };
    if input.until.trim().is_empty() {
        return fail(
            "until must not be empty",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    let database = context.database.clone();
    let ids = input.thread_ids.clone();
    let until = input.until.clone();
    let result =
        crate::services::snooze_threads(database, context.replicated_sync.clone(), ids, until)
            .await;
    if let Err(error) = result {
        let (message, outcome) = map_db_error(error);
        return fail(message, outcome, None, None, None);
    }
    let changes = mail_changed_for(&affected, OrganizeKind::Snooze);
    emit_mail_changed(&context.events, &changes);
    let count = input.thread_ids.len() as i64;
    ok(
        SnoozeThreadsOut {
            snoozed: input.thread_ids.clone(),
        },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- unsnooze_threads -----------------------------------------------------

async fn unsnooze_threads(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: UnsnoozeThreadsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(message) = policy::check_thread_batch(input.thread_ids.len()) {
        return fail(message, McpActivityOutcome::Refused, None, None, None);
    }
    let affected = match check_threads_visible(context, &input.thread_ids).await {
        Ok(accounts) => accounts,
        Err(ret) => return ret,
    };
    let database = context.database.clone();
    let ids = input.thread_ids.clone();
    let result =
        crate::services::return_snoozed_threads(database, context.replicated_sync.clone(), ids)
            .await;
    if let Err(error) = result {
        let (message, outcome) = map_db_error(error);
        return fail(message, outcome, None, None, None);
    }
    let changes = mail_changed_for(&affected, OrganizeKind::Unsnooze);
    emit_mail_changed(&context.events, &changes);
    let count = input.thread_ids.len() as i64;
    ok(
        UnsnoozeThreadsOut {
            returned: input.thread_ids.clone(),
        },
        None,
        None,
        None,
        Some(count),
    )
}
