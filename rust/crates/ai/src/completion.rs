//! One-shot text generation: a free-form prompt with an optional system instruction.
//!
//! Shares provider validation, endpoint normalization, the fixed output-token
//! budget and response text extraction with commit and pull request generation.
//! Callers own their prompt text; hosts resolve credentials and perform HTTP.

use super::generation::{
    chat_token_field, commit_endpoint_error, commit_protocol, COMMIT_OUTPUT_TOKEN_BUDGET,
};
use super::provider_request::{
    encode_body, endpoint_url, response_text, strip_fence, PromptRequest, ResponseError,
};
use super::{CommitRequestPlan, Provider};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum UTF-8 bytes of one completion prompt. It matches the bound the
/// plugin host method `lithe/host/ai/generate` enforces.
pub const COMPLETION_PROMPT_BYTES: usize = 32_000;
/// Maximum UTF-8 bytes of one completion system instruction, matching the
/// plugin host method `lithe/host/ai/generate`.
pub const COMPLETION_SYSTEM_BYTES: usize = 16_000;
/// System instruction sent when the caller omits `system` or leaves it blank.
pub const COMPLETION_DEFAULT_SYSTEM: &str = "You answer the user's request directly. \
     Return only the requested text, without commentary, labels or Markdown fences.";

/// Reasoning efforts every AI generation feature accepts; `default` omits the field.
const REASONING_EFFORTS: [&str; 8] = [
    "default", "none", "minimal", "low", "medium", "high", "xhigh", "max",
];

/// User preferences for one generated text.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionOptions {
    /// Same values as commit generation; `default` omits the field.
    #[serde(default = "default_reasoning_effort")]
    pub reasoning_effort: String,
}

fn default_reasoning_effort() -> String {
    "default".to_owned()
}

impl Default for CompletionOptions {
    fn default() -> Self {
        Self {
            reasoning_effort: default_reasoning_effort(),
        }
    }
}

/// Plans a credential-free request for one generated text.
///
/// Errors are stable codes: provider, endpoint and option failures reuse the
/// `AI_COMMIT_*` codes of the shared provider contract, and the prompt bounds
/// have codes of their own so a caller can tell a blank prompt from a provider
/// that refused the request.
pub fn plan_completion(
    provider: &Provider,
    options: &CompletionOptions,
    system: &str,
    prompt: &str,
) -> Result<CommitRequestPlan, &'static str> {
    if provider.model.trim().is_empty() || provider.id.is_empty() || provider.model.len() > 512 {
        return Err("AI_COMMIT_INVALID_PROVIDER");
    }
    if !matches!(provider.authentication.as_str(), "bearer" | "apiKey") {
        return Err("AI_COMMIT_INVALID_PROVIDER");
    }
    let protocol = commit_protocol(&provider.api_protocol)?;
    let endpoint = endpoint_url(
        &provider.endpoint,
        protocol,
        &provider.model,
        provider.allows_insecure_http,
    )
    .map_err(commit_endpoint_error)?;
    if !REASONING_EFFORTS.contains(&options.reasoning_effort.as_str()) {
        return Err("AI_COMMIT_INVALID_OPTIONS");
    }
    if prompt.trim().is_empty() {
        return Err("AI_COMPLETION_EMPTY_PROMPT");
    }
    if prompt.len() > COMPLETION_PROMPT_BYTES {
        return Err("AI_COMPLETION_PROMPT_TOO_LONG");
    }
    if system.len() > COMPLETION_SYSTEM_BYTES {
        return Err("AI_COMPLETION_SYSTEM_TOO_LONG");
    }
    // A blank instruction becomes Core's fixed default, like the inline edit
    // instruction, so every protocol receives a nonempty system message.
    let system = match system.trim() {
        "" => COMPLETION_DEFAULT_SYSTEM,
        trimmed => trimmed,
    };
    let body = encode_body(
        protocol,
        &PromptRequest {
            model: &provider.model,
            system,
            user: prompt,
            output_tokens: COMMIT_OUTPUT_TOKEN_BUDGET,
            reasoning_effort: (options.reasoning_effort != "default")
                .then_some(options.reasoning_effort.as_str()),
            temperature: None,
            chat_token_field: chat_token_field(&provider.chat_token_limit_field),
        },
    );
    Ok(CommitRequestPlan {
        url: endpoint.to_string(),
        body,
    })
}

/// Extracts the generated text of a complete, non-streaming completion response.
///
/// The text is trimmed and one Markdown fence wrapping the whole answer is
/// removed, the same way the other AI decoders treat model output. A truncated
/// generation is `AI_COMMIT_OUTPUT_LIMIT` so partial text is never presented
/// as the answer; missing or blank text is `AI_COMPLETION_EMPTY_RESPONSE`.
pub fn decode_completion(protocol: &str, response: &Value) -> Result<String, &'static str> {
    let raw = response_text(commit_protocol(protocol)?, response)
        .map_err(|ResponseError::OutputLimit| "AI_COMMIT_OUTPUT_LIMIT")?;
    let text = strip_fence(&raw).trim();
    if text.is_empty() {
        return Err("AI_COMPLETION_EMPTY_RESPONSE");
    }
    Ok(text.to_owned())
}
