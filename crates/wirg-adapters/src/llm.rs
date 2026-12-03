//! HTTP LLM rule-mapping adapter enforcing 4096+ token budgets and truncation detection.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use wirg_abi::{
    KeyCode, LlmError, LlmMappingPort, LlmMappingProposal, LlmMappingRequest, RuleMapping,
    MIN_LLM_MAX_TOKENS,
};

/// Configuration for an OpenAI-compatible Chat Completions endpoint.
#[derive(Debug, Clone)]
pub struct LlmEndpointConfig {
    /// Full HTTPS URL (e.g., `https://api.openai.com/v1/chat/completions`).
    pub endpoint_url: String,
    /// Model identifier (e.g., `gpt-4o-mini`).
    pub model: String,
    /// Bearer API key.
    pub api_key: String,
    /// HTTP request timeout in seconds (default 60s).
    pub timeout_secs: u64,
}

/// HTTP adapter implementing `LlmMappingPort`.
#[derive(Debug, Clone)]
pub struct HttpLlmAdapter {
    config: LlmEndpointConfig,
}

impl HttpLlmAdapter {
    /// Creates a new HTTP LLM adapter.
    #[must_use]
    pub const fn new(config: LlmEndpointConfig) -> Self {
        Self { config }
    }
}

#[derive(Serialize)]
struct ChatCompletionBody<'a> {
    model: &'a str,
    max_tokens: u32,
    temperature: f32,
    messages: [ChatMessage<'a>; 2],
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    finish_reason: Option<String>,
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: Option<String>,
}

#[derive(Deserialize)]
struct RawProposalPayload {
    summary: String,
    rules: Vec<RawRuleItem>,
}

#[derive(Deserialize)]
struct RawRuleItem {
    id: String,
    trigger: String,
    output: String,
    min_interval_ms: u64,
    max_interval_ms: u64,
}

/// Parses an OpenAI-compatible Chat Completions JSON response into [`LlmMappingProposal`],
/// rejecting `finish_reason == "length"` to prevent silent JSON truncation regressions.
///
/// # Errors
/// Returns [`LlmError::TruncatedOutput`] or [`LlmError::InvalidSchema`].
pub fn parse_chat_completion_json(raw_response: &str) -> Result<LlmMappingProposal, LlmError> {
    let parsed: ChatCompletionResponse = serde_json::from_str(raw_response)
        .map_err(|e| LlmError::InvalidSchema(format!("malformed response JSON: {e}")))?;

    let choice = parsed
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| LlmError::InvalidSchema("missing choices[0]".to_string()))?;

    if choice.finish_reason.as_deref() == Some("length") {
        return Err(LlmError::TruncatedOutput);
    }

    let content = choice
        .message
        .content
        .ok_or_else(|| LlmError::InvalidSchema("missing message content".to_string()))?;
    let trimmed = strip_markdown_json_fence(&content);

    let payload: RawProposalPayload = serde_json::from_str(trimmed)
        .map_err(|e| LlmError::InvalidSchema(format!("invalid proposal JSON: {e}")))?;

    let mut rules = Vec::with_capacity(payload.rules.len());
    for item in payload.rules {
        let trigger = KeyCode::new(&item.trigger)
            .map_err(|e| LlmError::InvalidSchema(format!("invalid trigger key: {e}")))?;
        let output = KeyCode::new(&item.output)
            .map_err(|e| LlmError::InvalidSchema(format!("invalid output key: {e}")))?;
        rules.push(RuleMapping {
            id: item.id,
            trigger,
            output,
            min_interval_ms: item.min_interval_ms,
            max_interval_ms: item.max_interval_ms,
        });
    }

    Ok(LlmMappingProposal {
        summary: payload.summary,
        rules,
    })
}

fn strip_markdown_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```json") {
        return rest.trim().strip_suffix("```").unwrap_or(rest).trim();
    }
    if let Some(rest) = trimmed.strip_prefix("```") {
        return rest.trim().strip_suffix("```").unwrap_or(rest).trim();
    }
    trimmed
}

impl LlmMappingPort for HttpLlmAdapter {
    fn propose_rules(&self, req: &LlmMappingRequest) -> Result<LlmMappingProposal, LlmError> {
        if self.config.api_key.trim().is_empty() {
            return Err(LlmError::Unauthorized);
        }
        let max_tokens = req.max_tokens().max(MIN_LLM_MAX_TOKENS);
        let body = ChatCompletionBody {
            model: &self.config.model,
            max_tokens,
            temperature: 0.1,
            messages: [
                ChatMessage {
                    role: "system",
                    content: "Return strict JSON: {\"summary\": string, \"rules\": [{\"id\": string, \"trigger\": string, \"output\": string, \"min_interval_ms\": number, \"max_interval_ms\": number}]}",
                },
                ChatMessage {
                    role: "user",
                    content: req.prompt(),
                },
            ],
        };

        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(self.config.timeout_secs.max(10))))
            .build()
            .new_agent();

        let payload = serde_json::to_string(&body)
            .map_err(|e| LlmError::InvalidSchema(format!("failed to serialize request: {e}")))?;
        let mut resp = agent
            .post(&self.config.endpoint_url)
            .header("Authorization", &format!("Bearer {}", self.config.api_key))
            .header("Content-Type", "application/json")
            .send(payload.as_str())
            .map_err(|e| LlmError::Transport(e.to_string()))?;

        let raw_text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| LlmError::Transport(e.to_string()))?;

        parse_chat_completion_json(&raw_text)
    }
}
