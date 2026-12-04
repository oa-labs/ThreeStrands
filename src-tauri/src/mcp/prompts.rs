//! MCP prompts (`docs/mcp-server-design.md`, "MCP prompts"). Three
//! command-style prompts mirror the app's briefing flows with
//! ThreeStrands data: `morning_briefing`, `end_of_day`, and
//! `prepare_meeting`. Each assembles instructions that name the tools
//! to call; none carries mail content, so `prompts/list` and
//! `prompts/get` answer without the client-approval gate (the tools
//! they name are gated themselves).

use rmcp::model::{GetPromptResult, Prompt, PromptArgument, PromptMessage, Role};

const MORNING_BRIEFING: &str = "morning_briefing";
const END_OF_DAY: &str = "end_of_day";
const PREPARE_MEETING: &str = "prepare_meeting";

/// Every prompt the server advertises, in display order.
pub fn prompt_definitions() -> Vec<Prompt> {
    vec![
        Prompt::new(
            MORNING_BRIEFING,
            Some(
                "Prepare for the day: Today's agenda, unread Important mail, open promises, and the day's meetings."
                    .to_string(),
            ),
            None,
        ),
        Prompt::new(
            END_OF_DAY,
            Some(
                "Wrap up the day: unanswered threads, tasks due, and drafts awaiting send."
                    .to_string(),
            ),
            None,
        ),
        Prompt::new(
            PREPARE_MEETING,
            Some(
                "Prepare for one meeting: the event's own details, related threads, notes, and open commitments."
                    .to_string(),
            ),
            Some(vec![PromptArgument::new("eventId")
                .with_description("The event id from list_events to prepare for.")
                .with_required(true)]),
        ),
    ]
}

/// Assembles one prompt's instructions. The texts are fixed templates:
/// they name tools and say what to ask for, and carry no mail content.
/// Unknown names and a missing `eventId` are refusals, never panics.
pub fn get_prompt(
    name: &str,
    arguments: Option<rmcp::model::JsonObject>,
) -> Result<GetPromptResult, String> {
    let text = match name {
        MORNING_BRIEFING => morning_briefing_text(),
        END_OF_DAY => end_of_day_text(),
        PREPARE_MEETING => {
            let event_id = arguments
                .as_ref()
                .and_then(|object| object.get("eventId"))
                .and_then(|value| value.as_str())
                .ok_or_else(|| "prepare_meeting needs an eventId argument".to_string())?;
            crate::mcp::policy::check_id_text("eventId", event_id)?;
            prepare_meeting_text(event_id)
        }
        other => return Err(format!("unknown prompt: {other}")),
    };
    Ok(GetPromptResult::new(vec![PromptMessage::new_text(
        Role::User,
        text,
    )]))
}

fn morning_briefing_text() -> String {
    "Prepare a morning briefing for the user with these ThreeStrands tools, in order:\n\
     1. Call get_today for today's agenda, unread mail needing attention, open promises, and due tasks.\n\
     2. Call list_open_promises to list possible commitments from recent sent mail.\n\
     3. Call list_events with today's start and end (RFC 3339, today's local timezone) for the day's meetings.\n\
     Summarize Today first, then today's meetings in time order, then open promises and due tasks. \
     Keep it scannable: headings plus one line per item. Do not invent mail or events; only report what the tools returned."
        .to_string()
}

fn end_of_day_text() -> String {
    "Wrap up the user's day with these ThreeStrands tools, in order:\n\
     1. Call get_today for the remaining unread mail and due tasks.\n\
     2. Call list_tasks for open tasks due today or earlier, and list_drafts for drafts awaiting send.\n\
     List unanswered threads from get_today, tasks due, and drafts still unsent. \
     Suggest the next action per item in one short line. Do not invent mail, tasks, or drafts."
        .to_string()
}

fn prepare_meeting_text(event_id: &str) -> String {
    format!(
        "Prepare the user for one meeting, identified by event id {event_id}. Use these ThreeStrands tools:\n\
         1. Call list_events over a range covering that time to read the event's title, time, attendees, and notes.\n\
         2. Call search_threads for the event's title and main attendee names to find related threads.\n\
         3. Call search_notes, then get_note on the best hit, for any notes about the meeting.\n\
         4. Call list_open_promises for open commitments related to the attendees.\n\
         Brief: what, when, with whom, what was discussed in the related threads, any notes, and open commitments. \
         Do not invent mail, notes, or commitments; only report what the tools returned."
    )
}

#[cfg(test)]
mod tests {
    use super::{get_prompt, prompt_definitions, END_OF_DAY, MORNING_BRIEFING, PREPARE_MEETING};

    fn text(name: &str, arguments: Option<serde_json::Map<String, serde_json::Value>>) -> String {
        let result = get_prompt(name, arguments).unwrap();
        assert_eq!(result.messages.len(), 1);
        match &result.messages[0].content {
            rmcp::model::ContentBlock::Text(text) => text.text.clone(),
            other => panic!("expected text content, got {other:?}"),
        }
    }

    #[test]
    fn prompts_name_their_tools_and_carry_no_mail_content() {
        let definitions = prompt_definitions();
        let names: Vec<&str> = definitions
            .iter()
            .map(|prompt| prompt.name.as_str())
            .collect();
        assert_eq!(names, vec![MORNING_BRIEFING, END_OF_DAY, PREPARE_MEETING]);
        // A distinctive fixture subject must appear nowhere: the texts
        // are templates that name tools, never populated with mail.
        let distinctive = "distinctive-fixture-subject";
        let cases: &[(&str, &[&str])] = &[
            (
                MORNING_BRIEFING,
                &["get_today", "list_open_promises", "list_events"],
            ),
            (END_OF_DAY, &["get_today", "list_tasks", "list_drafts"]),
            (
                PREPARE_MEETING,
                &[
                    "list_events",
                    "search_threads",
                    "search_notes",
                    "list_open_promises",
                ],
            ),
        ];
        for &(name, wants) in cases {
            let assembled = text(
                name,
                if name == PREPARE_MEETING {
                    // Only the event id is echoed: it is a reference the
                    // client passed in, never mail content.
                    Some(serde_json::Map::from_iter([(
                        "eventId".to_string(),
                        serde_json::json!("primary:abc"),
                    )]))
                } else {
                    None
                },
            );
            for tool in wants {
                assert!(assembled.contains(tool), "{name} should name {tool}");
            }
            assert!(
                !assembled.contains(distinctive),
                "{name} must not carry mail content"
            );
        }
    }

    #[test]
    fn prepare_meeting_echoes_only_the_event_id() {
        let name = "primary:abc123";
        let assembled = text(
            PREPARE_MEETING,
            Some(serde_json::Map::from_iter([(
                "eventId".to_string(),
                serde_json::json!(name),
            )])),
        );
        assert!(assembled.contains(name));
        // The event id is the only client value echoed; no mail text.
        assert!(!assembled.contains("subject:"));
    }

    #[test]
    fn unknown_prompts_and_missing_ids_are_refused() {
        assert!(get_prompt("nope", None).is_err());
        assert!(get_prompt(PREPARE_MEETING, None).is_err());
        assert!(get_prompt(PREPARE_MEETING, Some(serde_json::Map::new())).is_err());
        let empty = serde_json::Map::from_iter([("eventId".to_string(), serde_json::json!("   "))]);
        assert!(get_prompt(PREPARE_MEETING, Some(empty)).is_err());
        let long = serde_json::Map::from_iter([(
            "eventId".to_string(),
            serde_json::json!("x".repeat(crate::mcp::policy::MAX_ID_CHARS + 1)),
        )]);
        assert!(get_prompt(PREPARE_MEETING, Some(long)).is_err());
    }
}
