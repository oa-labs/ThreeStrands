use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::manifest::Feature;
use super::output::strip_markdown_fences;
use super::provider::{
    call_provider_reply, reply_was_cut_off, AiCall, AiProvider, OutputSchema, Reasoning,
    STRUCTURED_OUTPUT_TOKENS,
};

const MAX_NOTE_BYTES: usize = 24_000;
const MAX_CANDIDATES: usize = 200;
const MAX_OUTPUT_BYTES: usize = 16_000;

pub(super) const SYSTEM_PROMPT: &str = concat!(
    "Suggest Markdown formatting for a note. ",
    super::prompts::untrusted_data_guard!("Note contents"),
    r#"
Return a JSON object with an edits array. Each edit has a one-based line number from candidateLines and one style: heading, subheading, bullet, numbered, or quote. Choose heading for a section label, subheading for a label within a section, bullet for an item in an obvious list, numbered for a step in an obvious ordered sequence, and quote for a clearly quoted passage. Leave regular prose alone. The app will insert the appropriate Markdown prefix before the existing text. Use each line at most once. Return an empty edits array if no formatting is clearly helpful."#
);

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NoteCleanupRequest {
    markdown: String,
    candidate_lines: Vec<usize>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NoteLayoutEdit {
    line: usize,
    style: NoteLayoutStyle,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum NoteLayoutStyle {
    Heading,
    Subheading,
    Bullet,
    Numbered,
    Quote,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteLayoutResponse {
    edits: Vec<NoteLayoutEdit>,
}

fn parse_edits(content: &str, candidates: &HashSet<usize>) -> Result<Vec<NoteLayoutEdit>, String> {
    let invalid = "The AI provider returned invalid note formatting suggestions.";
    if content.len() > MAX_OUTPUT_BYTES {
        return Err(invalid.into());
    }
    let response: NoteLayoutResponse =
        serde_json::from_str(strip_markdown_fences(content)).map_err(|_| invalid)?;
    let mut seen = HashSet::new();
    if response
        .edits
        .iter()
        .any(|edit| !candidates.contains(&edit.line) || !seen.insert(edit.line))
    {
        return Err(invalid.into());
    }
    Ok(response.edits)
}

pub(crate) async fn suggest(
    request: NoteCleanupRequest,
    provider: AiProvider,
    model: &str,
    endpoint: Option<&str>,
    reasoning: Reasoning,
    api_key: &str,
) -> Result<Vec<NoteLayoutEdit>, String> {
    if request.markdown.len() > MAX_NOTE_BYTES || request.candidate_lines.len() > MAX_CANDIDATES {
        return Err("This note is too long for AI formatting.".into());
    }
    let line_count = request.markdown.lines().count();
    let candidates: HashSet<_> = request.candidate_lines.iter().copied().collect();
    if candidates.len() != request.candidate_lines.len()
        || candidates
            .iter()
            .any(|line| !(1..=line_count).contains(line))
    {
        return Err("Invalid note formatting candidates.".into());
    }
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let prompt =
        serde_json::to_string(&request).map_err(|_| "Could not prepare note formatting.")?;
    let schema = OutputSchema {
        name: "note_cleanup",
        description: "Formatting choices for existing lines of a note",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["edits"],
            "properties": {
                "edits": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["line", "style"],
                        "properties": {
                            "line": { "type": "integer" },
                            "style": { "type": "string", "enum": ["heading", "subheading", "bullet", "numbered", "quote"] }
                        }
                    }
                }
            }
        }),
    };
    let reply = call_provider_reply(
        AiCall {
            feature: Feature::NoteCleanup,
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
        return Err("The AI provider did not finish its formatting suggestions.".into());
    }
    parse_edits(&reply.content, &candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sends_only_the_selected_note_text_and_candidate_lines() {
        use axum::{routing::post, Json, Router};

        let app = Router::new().route(
            "/chat/completions",
            post(|Json(payload): Json<serde_json::Value>| async move {
                assert_eq!(payload["messages"][0]["content"], SYSTEM_PROMPT);
                let input: serde_json::Value =
                    serde_json::from_str(payload["messages"][1]["content"].as_str().unwrap())
                        .unwrap();
                assert_eq!(
                    input,
                    json!({ "markdown": "Garden supplies", "candidateLines": [1] })
                );
                Json(json!({
                    "choices": [{
                        "message": { "content": r#"{"edits":[{"line":1,"style":"heading"}]}"# },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
        let (endpoint, server) = crate::test_util::serve(app).await;
        let edits = suggest(
            NoteCleanupRequest {
                markdown: "Garden supplies".into(),
                candidate_lines: vec![1],
            },
            AiProvider::Custom,
            "note-layout-test",
            Some(&endpoint),
            Reasoning::Default,
            "key",
        )
        .await
        .unwrap();
        assert_eq!(
            edits,
            vec![NoteLayoutEdit {
                line: 1,
                style: NoteLayoutStyle::Heading
            }]
        );
        server.abort();
    }

    #[test]
    fn accepts_only_known_lines_and_formatting_styles() {
        let candidates = HashSet::from([2, 4]);
        assert_eq!(
            parse_edits(r#"{"edits":[{"line":2,"style":"heading"}]}"#, &candidates).unwrap(),
            vec![NoteLayoutEdit {
                line: 2,
                style: NoteLayoutStyle::Heading
            }]
        );
        assert_eq!(
            parse_edits(
                r#"{"edits":[{"line":2,"style":"numbered"},{"line":4,"style":"quote"}]}"#,
                &candidates
            )
            .unwrap(),
            vec![
                NoteLayoutEdit {
                    line: 2,
                    style: NoteLayoutStyle::Numbered
                },
                NoteLayoutEdit {
                    line: 4,
                    style: NoteLayoutStyle::Quote
                }
            ]
        );
        assert!(parse_edits(r#"{"edits":[]}"#, &candidates)
            .unwrap()
            .is_empty());
        for invalid in [
            r#"{"edits":[{"line":3,"style":"heading"}]}"#,
            r#"{"edits":[{"line":2,"style":"heading"},{"line":2,"style":"bullet"}]}"#,
            r#"{"edits":[{"line":2,"style":"replace"}]}"#,
            r#"{"edits":[{"line":2,"style":"heading","text":"New text"}]}"#,
        ] {
            assert!(parse_edits(invalid, &candidates).is_err());
        }
    }
}
