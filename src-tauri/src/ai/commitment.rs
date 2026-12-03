//! Stage 2 AI confirmation for candidate commitments in recent sent mail.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::manifest::Feature;
use super::output::strip_markdown_fences;
use super::provider::{
    call_provider_reply, reply_was_cut_off, AiCall, AiProvider, OutputSchema, Reasoning,
    STRUCTURED_OUTPUT_TOKENS,
};

pub(crate) const MAX_BATCH_CANDIDATES: usize = 20;
pub(crate) const MAX_SUBJECT_CHARS: usize = 200;
pub(crate) const MAX_CONTEXT_CHARS: usize = 800;
const MAX_OUTPUT_BYTES: usize = 16_000;

pub(crate) const SYSTEM_PROMPT: &str = concat!(
    "You decide whether sentences in the user's sent emails are real commitments that still need follow-up.\n",
    super::prompts::untrusted_data_guard!("Sent email subjects and excerpts in the input JSON"),
    r#"
Evaluate each item in items and return a JSON object matching the schema with no markdown fences.
For each item, echo its messageId and set isCommitment:
- Set isCommitment to true only when the sender is making a concrete, actionable commitment or follow-up promise they still need to carry out for someone else (e.g., sending a file, checking on something, scheduling, following up, taking care of a task).
- Set isCommitment to false for casual remarks, acceptance or resignation (e.g., "I will live with this set up"), negations ("I will not send it", "I won't be able to make it"), pleasantries or thanks, attendance or availability statements ("I'll be there at 3"), requests to the recipient, or actions already completed in the email itself.
Return exactly one entry for each input item."#
);

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommitmentCandidateInput {
    pub message_id: String,
    pub subject: String,
    pub candidate_sentence: String,
    pub context: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CommitmentVerdict {
    pub message_id: String,
    pub is_commitment: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitmentVerifyResponse {
    items: Vec<CommitmentVerdict>,
}

pub(crate) fn output_schema() -> OutputSchema {
    OutputSchema {
        name: "commitment_verification",
        description: "Confirmation verdicts for candidate sent-mail commitments.",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["items"],
            "properties": {
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["messageId", "isCommitment"],
                        "properties": {
                            "messageId": { "type": "string" },
                            "isCommitment": { "type": "boolean" }
                        }
                    }
                }
            }
        }),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

fn parse_verdicts(
    content: &str,
    expected_ids: &HashSet<&str>,
) -> Result<Vec<CommitmentVerdict>, String> {
    let invalid = "The AI provider returned invalid commitment verification results.";
    if content.len() > MAX_OUTPUT_BYTES {
        return Err(invalid.into());
    }
    let response: CommitmentVerifyResponse =
        serde_json::from_str(strip_markdown_fences(content)).map_err(|_| invalid)?;
    let mut seen = HashSet::new();
    for verdict in &response.items {
        if !expected_ids.contains(verdict.message_id.as_str())
            || !seen.insert(verdict.message_id.as_str())
        {
            return Err(invalid.into());
        }
    }
    Ok(response.items)
}

pub(crate) async fn verify(
    candidates: &[CommitmentCandidateInput],
    provider: AiProvider,
    model: &str,
    endpoint: Option<&str>,
    reasoning: Reasoning,
    api_key: &str,
) -> Result<Vec<CommitmentVerdict>, String> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let bounded: Vec<CommitmentCandidateInput> = candidates
        .iter()
        .take(MAX_BATCH_CANDIDATES)
        .map(|candidate| CommitmentCandidateInput {
            message_id: candidate.message_id.clone(),
            subject: truncate_chars(&candidate.subject, MAX_SUBJECT_CHARS),
            candidate_sentence: candidate.candidate_sentence.clone(),
            context: truncate_chars(&candidate.context, MAX_CONTEXT_CHARS),
        })
        .collect();
    let expected_ids: HashSet<&str> = bounded
        .iter()
        .map(|candidate| candidate.message_id.as_str())
        .collect();
    let prompt = serde_json::to_string(&json!({ "items": bounded }))
        .map_err(|_| "Could not prepare commitment verification request.")?;
    let schema = output_schema();
    let reply = call_provider_reply(
        AiCall {
            feature: Feature::CommitmentVerification,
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
        return Err("The AI provider did not finish commitment verification.".into());
    }
    parse_verdicts(&reply.content, &expected_ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};

    fn sample_candidate(id: &str, sentence: &str) -> CommitmentCandidateInput {
        CommitmentCandidateInput {
            message_id: id.into(),
            subject: "Zoom setup".into(),
            candidate_sentence: sentence.into(),
            context: sentence.into(),
        }
    }

    #[tokio::test]
    async fn empty_candidates_returns_ok_without_calling_provider() {
        let verdicts = verify(
            &[],
            AiProvider::Custom,
            "test-model",
            Some("http://127.0.0.1:1"),
            Reasoning::Off,
            "key",
        )
        .await
        .unwrap();
        assert!(verdicts.is_empty());
    }

    #[tokio::test]
    async fn verifies_batch_and_parses_structured_verdicts() {
        let app = Router::new().route(
            "/chat/completions",
            post(|Json(payload): Json<serde_json::Value>| async move {
                assert_eq!(payload["messages"][0]["content"], SYSTEM_PROMPT);
                let input: serde_json::Value =
                    serde_json::from_str(payload["messages"][1]["content"].as_str().unwrap())
                        .unwrap();
                assert_eq!(input["items"].as_array().unwrap().len(), 2);
                Json(json!({
                    "choices": [{
                        "message": {
                            "content": r#"{"items":[{"messageId":"m1","isCommitment":false},{"messageId":"m2","isCommitment":true}]}"#
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
        let (endpoint, server) = crate::test_util::serve(app).await;
        let verdicts = verify(
            &[
                sample_candidate(
                    "m1",
                    "While I seriously dislike Zoom, I will live with this set up",
                ),
                sample_candidate("m2", "I'll handle the migration tomorrow"),
            ],
            AiProvider::Custom,
            "fast-model",
            Some(&endpoint),
            Reasoning::Off,
            "key",
        )
        .await
        .unwrap();
        assert_eq!(
            verdicts,
            vec![
                CommitmentVerdict {
                    message_id: "m1".into(),
                    is_commitment: false,
                },
                CommitmentVerdict {
                    message_id: "m2".into(),
                    is_commitment: true,
                },
            ]
        );
        server.abort();
    }

    #[tokio::test]
    async fn rejects_truncated_provider_reply() {
        let app = Router::new().route(
            "/chat/completions",
            post(|| async {
                Json(json!({
                    "choices": [{
                        "message": { "content": r#"{"items":[{"messageId":"m1","isCommitment":true}]}"# },
                        "finish_reason": "length"
                    }]
                }))
            }),
        );
        let (endpoint, server) = crate::test_util::serve(app).await;
        let error = verify(
            &[sample_candidate("m1", "I will send it")],
            AiProvider::Custom,
            "fast-model",
            Some(&endpoint),
            Reasoning::Off,
            "key",
        )
        .await
        .unwrap_err();
        assert!(error.contains("ran out of output space"), "got: {error}");
        server.abort();
    }

    #[test]
    fn rejects_unknown_or_duplicate_message_ids() {
        let expected = HashSet::from(["m1", "m2"]);
        assert_eq!(
            parse_verdicts(
                r#"{"items":[{"messageId":"m1","isCommitment":true}]}"#,
                &expected,
            )
            .unwrap(),
            vec![CommitmentVerdict {
                message_id: "m1".into(),
                is_commitment: true,
            }]
        );
        for invalid in [
            r#"{"items":[{"messageId":"m3","isCommitment":true}]}"#,
            r#"{"items":[{"messageId":"m1","isCommitment":true},{"messageId":"m1","isCommitment":false}]}"#,
            r#"{"items":[{"messageId":"m1","isCommitment":"yes"}]}"#,
            r#"{"items":[{"messageId":"m1","isCommitment":true,"extra":1}]}"#,
        ] {
            assert!(parse_verdicts(invalid, &expected).is_err(), "{invalid}");
        }
    }
}
