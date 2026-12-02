use serde::{Deserialize, Serialize};
use serde_json::json;

use super::context::{bounded_bodies, truncate_chars, MAX_BODY_CHARS};
use super::manifest::Feature;
use super::output::strip_markdown_fences;
use super::provider::{
    call_provider_reply, reply_was_cut_off, AiCall, AiProvider, OutputSchema, Reasoning,
    STRUCTURED_OUTPUT_TOKENS,
};

const MAX_INSTRUCTION_CHARS: usize = 2_000;
const MAX_LINKS: usize = 40;
const MAX_LABEL_CHARS: usize = 240;
const MAX_OUTPUT_BYTES: usize = 16_000;

const SYSTEM_PROMPT: &str = concat!(
    "Draft a short, standalone reference note from one email. ",
    super::prompts::untrusted_data_guard!("The email and link labels"),
    r#"
Follow the user's instruction within this drafting task. Give the note a short searchable title.
Write plain prose that preserves the requested facts and their status. A reminder or scheduled
renewal does not mean the renewal has happened. Omit unknown details. If an essential requested
detail is missing, say so briefly. Use no URLs, Markdown links, HTML, or task markers in the
title or body. To include a link, return its zero-based index from the supplied link labels.
Select only links relevant to the instruction, and leave the list empty if none match.
"#
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EmailNoteInput {
    pub thread_id: String,
    pub message_id: String,
    pub instruction: String,
    pub link_labels: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EmailNoteDraft {
    title: String,
    body: String,
    link_indexes: Vec<usize>,
}

fn parse_draft(content: &str, link_count: usize) -> Result<EmailNoteDraft, String> {
    let invalid = "The AI provider returned an invalid note draft.";
    if content.len() > MAX_OUTPUT_BYTES {
        return Err(invalid.into());
    }
    let mut draft: EmailNoteDraft =
        serde_json::from_str(strip_markdown_fences(content)).map_err(|_| invalid)?;
    draft.title = crate::notes::clean_note_title(&draft.title).map_err(|_| invalid)?;
    draft.body = draft.body.trim().to_string();
    if draft.body.is_empty()
        || [&draft.title, &draft.body].iter().any(|text| {
            let lower = text.to_ascii_lowercase();
            lower.contains("://") || lower.contains("www.") || text.contains(['[', ']', '<', '>'])
        })
        || draft.link_indexes.iter().any(|index| *index >= link_count)
        || crate::note_entities::parse("", &draft.body)
            .map_err(|_| invalid)?
            .items
            .iter()
            .any(|item| item.task)
    {
        return Err(invalid.into());
    }
    draft.link_indexes.sort_unstable();
    draft.link_indexes.dedup();
    Ok(draft)
}

pub(crate) async fn draft(
    request: EmailNoteInput,
    subject: &str,
    body: &str,
    sent_at: &str,
    provider: AiProvider,
    model: &str,
    endpoint: Option<&str>,
    reasoning: Reasoning,
    api_key: &str,
) -> Result<EmailNoteDraft, String> {
    let instruction = request.instruction.trim();
    if instruction.is_empty() || instruction.chars().count() > MAX_INSTRUCTION_CHARS {
        return Err(format!(
            "Enter an instruction of up to {MAX_INSTRUCTION_CHARS} characters."
        ));
    }
    if request.link_labels.len() > MAX_LINKS {
        return Err("Too many links in the note draft request.".into());
    }
    let labels: Vec<_> = request
        .link_labels
        .iter()
        .map(|label| truncate_chars(label, MAX_LABEL_CHARS))
        .collect();
    let bodies = bounded_bodies([body], MAX_BODY_CHARS);
    let prompt = json!({
        "email": { "subject": truncate_chars(subject, 300), "sentAt": sent_at, "text": bodies.first() },
        "instruction": instruction,
        "linkLabels": labels,
    }).to_string();
    let schema = OutputSchema {
        name: "email_note",
        description: "A standalone note and indexes of relevant source links",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["title", "body", "linkIndexes"],
            "properties": {
                "title": { "type": "string" },
                "body": { "type": "string" },
                "linkIndexes": { "type": "array", "items": { "type": "integer" } }
            }
        }),
    };
    let reply = call_provider_reply(
        AiCall {
            feature: Feature::EmailNote,
            provider,
            model,
            endpoint,
            system_prompt: SYSTEM_PROMPT,
            prompt: &prompt,
            max_tokens: STRUCTURED_OUTPUT_TOKENS,
            temperature: 0.0,
            schema: Some(&schema),
            api_key,
        },
        reasoning,
    )
    .await?;
    if reply_was_cut_off(&reply) {
        return Err("The AI provider did not finish the note draft.".into());
    }
    parse_draft(&reply.content, labels.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn provider_gets_one_message_with_numbered_link_labels() {
        use axum::{routing::post, Json, Router};

        let app = Router::new().route("/chat/completions", post(|Json(payload): Json<serde_json::Value>| async move {
            assert_eq!(payload["messages"][0]["content"], SYSTEM_PROMPT);
            let data: serde_json::Value = serde_json::from_str(payload["messages"][1]["content"].as_str().unwrap()).unwrap();
            assert_eq!(data, json!({
                "email": { "subject": "Equipment reservation", "sentAt": "2026-03-01T10:00:00Z", "text": "The reservation is pending." },
                "instruction": "Keep the status and access link.",
                "linkLabels": ["Open reservation (tickets.example.com)"]
            }));
            Json(json!({ "choices": [{
                "message": { "content": r#"{"title":"Equipment reservation","body":"The reservation is pending.","linkIndexes":[0]}"# },
                "finish_reason": "stop"
            }] }))
        }));
        let (endpoint, server) = crate::test_util::serve(app).await;
        let result = draft(
            EmailNoteInput {
                thread_id: "thread".into(),
                message_id: "message".into(),
                instruction: "Keep the status and access link.".into(),
                link_labels: vec!["Open reservation (tickets.example.com)".into()],
            },
            "Equipment reservation",
            "The reservation is pending.",
            "2026-03-01T10:00:00Z",
            AiProvider::Custom,
            "email-note-test",
            Some(&endpoint),
            Reasoning::Default,
            "key",
        )
        .await
        .unwrap();
        assert_eq!(result.link_indexes, [0]);
        server.abort();
    }

    #[test]
    fn a_draft_can_select_only_supplied_links_and_cannot_invent_urls_or_tasks() {
        let valid = r#"{"title":"Equipment reservation","body":"A reservation is pending.","linkIndexes":[1,1]}"#;
        assert_eq!(parse_draft(valid, 2).unwrap().link_indexes, [1]);
        assert!(parse_draft(valid, 1).is_err());
        for body in [
            "[Open](https://example.com)",
            "Visit https://example.com",
            "- ( ) Call the office",
        ] {
            let raw = json!({ "title": "Reference", "body": body, "linkIndexes": [] });
            assert!(parse_draft(&raw.to_string(), 0).is_err(), "{body}");
        }
    }
}
