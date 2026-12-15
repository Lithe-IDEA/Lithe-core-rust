//! Checking a provider the user sets up in Lithe's provider list: which of the four wire
//! protocols an address speaks, which models it lists, and whether one model answers.
//!
//! Core plans each request and decodes its answer; the host sends it with the key it keeps,
//! so no key is ever a command input or output. A decoded answer is one category of a
//! closed set, the HTTP status, the server's own error code and the models listed: nothing
//! of the server's text, which may quote a key, comes back.

use crate::provider_request::{endpoint_url, ChatTokenField, EndpointError, WireProtocol};
use crate::{AiError, AiErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// The host's budget for one exchange: resolving, connecting, sending and reading.
const TIMEOUT_MILLISECONDS: u64 = 20_000;
/// Largest answer the host reads for a list of models; relays may describe every model.
const LIST_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
/// Largest answer the host reads for a model test, which needs only status and error code.
const TEST_RESPONSE_BYTES: u64 = 64 * 1024;
/// Output budget of a model test: enough for every protocol's minimum, small enough to be cheap.
const TEST_OUTPUT_TOKENS: usize = 16;
/// Models one page of a list may ask for, where the protocol pages.
const PAGE_SIZE: &str = "1000";
/// Most models one decoded page may hold.
const MAX_MODELS: usize = 4096;
const MAX_MODEL_ID_BYTES: usize = 256;
const MAX_MODEL_NAME_BYTES: usize = 256;
const MAX_CODE_BYTES: usize = 64;
const MAX_PAGE_TOKEN_BYTES: usize = 1024;
const MAX_CONTEXT_WINDOW: u64 = 1_000_000_000;
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Every protocol, in the order detection prefers them.
const DETECTION_ORDER: [WireProtocol; 4] = [
    WireProtocol::Responses,
    WireProtocol::ChatCompletions,
    WireProtocol::AnthropicMessages,
    WireProtocol::GeminiGenerateContent,
];

fn invalid(code: &str) -> AiError {
    AiError::new(AiErrorCode::InvalidRequest, code)
}

fn invalid_payload() -> AiError {
    invalid("AI_PROVIDER_PROBE_INVALID_REQUEST")
}

fn protocol_name(protocol: WireProtocol) -> &'static str {
    match protocol {
        WireProtocol::Responses => "responses",
        WireProtocol::ChatCompletions => "chatCompletions",
        WireProtocol::AnthropicMessages => "anthropicMessages",
        WireProtocol::GeminiGenerateContent => "geminiGenerateContent",
    }
}

fn parse_protocol(name: &str) -> Result<WireProtocol, AiError> {
    WireProtocol::parse(name).ok_or_else(|| invalid("AI_PROVIDER_PROBE_UNKNOWN_PROTOCOL"))
}

fn endpoint_error(error: EndpointError) -> AiError {
    match error {
        EndpointError::Invalid => invalid("AI_PROVIDER_PROBE_INVALID_ENDPOINT"),
        EndpointError::Insecure => invalid("AI_PROVIDER_PROBE_INSECURE_ENDPOINT"),
    }
}

/// What a planned request asks of the provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Probe {
    /// Lists the models the provider serves.
    ListModels,
    /// Sends one model the smallest request its protocol takes.
    TestModel,
}

// ---------------------------------------------------------------------------
// Planning.

/// The Chat Completions output-limit field a probe sends when the host names none: the
/// modern field, which newer OpenAI models require. A gateway that only reads the
/// legacy field is named by the host as `max_tokens`.
fn default_chat_token_field() -> ChatTokenField {
    ChatTokenField::MaxCompletionTokens
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanRequest {
    protocol: String,
    base_url: String,
    probe: Probe,
    /// The model a test asks for; required for `testModel`.
    #[serde(default)]
    model: Option<String>,
    /// The `nextPageToken` of the page before, for a list that pages.
    #[serde(default)]
    page_token: Option<String>,
    #[serde(default)]
    allows_insecure_http: bool,
    /// The limit field the host's Chat Completions server reads, when the probe tests
    /// a model with that protocol; the other protocols encode their own limit.
    #[serde(default = "default_chat_token_field")]
    chat_token_limit_field: ChatTokenField,
}

/// Validates the endpoint, then removes a protocol path the user pasted with the address,
/// so the request path is appended exactly once.
fn base_url(endpoint: &str, allows_insecure_http: bool) -> Result<url::Url, AiError> {
    // Any protocol validates the address the same way; the path it appends is dropped.
    endpoint_url(
        endpoint,
        WireProtocol::ChatCompletions,
        "",
        allows_insecure_http,
    )
    .map_err(endpoint_error)?;
    let mut url = url::Url::parse(endpoint.trim()).map_err(|_| invalid_payload())?;
    let mut path = url.path().trim_end_matches('/').to_owned();
    for suffix in ["/chat/completions", "/responses", "/messages", "/models"] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            path = stripped.to_owned();
            break;
        }
    }
    if let Some((prefix, _)) = path.rsplit_once(":generateContent") {
        if let Some((models, _)) = prefix.rsplit_once('/') {
            path = models.strip_suffix("/models").unwrap_or(models).to_owned();
        }
    }
    url.set_path(&path);
    Ok(url)
}

fn list_url(
    protocol: WireProtocol,
    endpoint: &str,
    page_token: Option<&str>,
    allows_insecure_http: bool,
) -> Result<url::Url, AiError> {
    let mut url = base_url(endpoint, allows_insecure_http)?;
    let path = url.path().trim_end_matches('/').to_owned();
    let path = match protocol {
        WireProtocol::AnthropicMessages if !path.ends_with("/v1") => format!("{path}/v1/models"),
        _ => format!("{path}/models"),
    };
    url.set_path(&path);
    match protocol {
        WireProtocol::AnthropicMessages => {
            let mut query = url.query_pairs_mut();
            query.append_pair("limit", PAGE_SIZE);
            if let Some(token) = page_token {
                query.append_pair("after_id", token);
            }
        }
        WireProtocol::GeminiGenerateContent => {
            let mut query = url.query_pairs_mut();
            query.append_pair("pageSize", PAGE_SIZE);
            if let Some(token) = page_token {
                query.append_pair("pageToken", token);
            }
        }
        WireProtocol::Responses | WireProtocol::ChatCompletions => {}
    }
    Ok(url)
}

fn test_body(protocol: WireProtocol, model: &str, chat_token_field: ChatTokenField) -> Value {
    let prompt = "Reply with OK.";
    match protocol {
        WireProtocol::Responses => json!({
            "model": model, "input": prompt,
            "max_output_tokens": TEST_OUTPUT_TOKENS, "store": false
        }),
        WireProtocol::ChatCompletions => {
            // Both fields carry the same budget; which one a server reads is the host's
            // knowledge of that provider, so it names the field here.
            let mut body = json!({
                "model": model,
                "messages": [{"role": "user", "content": prompt}]
            });
            body[chat_token_field.field_name()] = json!(TEST_OUTPUT_TOKENS);
            body
        }
        WireProtocol::AnthropicMessages => json!({
            "model": model, "messages": [{"role": "user", "content": prompt}],
            "max_tokens": TEST_OUTPUT_TOKENS
        }),
        WireProtocol::GeminiGenerateContent => json!({
            "contents": [{"role": "user", "parts": [{"text": prompt}]}],
            "generationConfig": {"maxOutputTokens": TEST_OUTPUT_TOKENS}
        }),
    }
}

fn check_model_id(model: &str) -> Result<(), AiError> {
    if model.is_empty()
        || model.len() > MAX_MODEL_ID_BYTES
        || model.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid("AI_PROVIDER_PROBE_INVALID_MODEL"));
    }
    Ok(())
}

fn plan(
    protocol: WireProtocol,
    endpoint: &str,
    probe: Probe,
    model: Option<&str>,
    page_token: Option<&str>,
    allows_insecure_http: bool,
    chat_token_field: ChatTokenField,
) -> Result<Value, AiError> {
    if page_token.is_some_and(|token| {
        token.is_empty()
            || token.len() > MAX_PAGE_TOKEN_BYTES
            || probe != Probe::ListModels
            || matches!(
                protocol,
                WireProtocol::Responses | WireProtocol::ChatCompletions
            )
    }) {
        return Err(invalid_payload());
    }
    let (header, scheme) = match protocol {
        WireProtocol::Responses | WireProtocol::ChatCompletions => ("Authorization", "bearer"),
        WireProtocol::AnthropicMessages => ("x-api-key", "raw"),
        WireProtocol::GeminiGenerateContent => ("x-goog-api-key", "raw"),
    };
    let mut headers = json!({"Accept": "application/json"});
    if protocol == WireProtocol::AnthropicMessages {
        headers["anthropic-version"] = json!(ANTHROPIC_VERSION);
    }
    let mut plan = match probe {
        Probe::ListModels => json!({
            "method": "GET",
            "url": list_url(protocol, endpoint, page_token, allows_insecure_http)?.to_string(),
            "maximumResponseBytes": LIST_RESPONSE_BYTES,
        }),
        Probe::TestModel => {
            let model = model.ok_or_else(|| invalid("AI_PROVIDER_PROBE_INVALID_MODEL"))?;
            check_model_id(model)?;
            let mut base = base_url(endpoint, allows_insecure_http)?;
            if protocol == WireProtocol::GeminiGenerateContent {
                // Gemini names the model under the `models` collection.
                let path = format!("{}/models", base.path().trim_end_matches('/'));
                base.set_path(&path);
            }
            let url = endpoint_url(base.as_str(), protocol, model, allows_insecure_http)
                .map_err(endpoint_error)?;
            headers["Content-Type"] = json!("application/json");
            json!({
                "method": "POST",
                "url": url.to_string(),
                "body": test_body(protocol, model, chat_token_field),
                "maximumResponseBytes": TEST_RESPONSE_BYTES,
            })
        }
    };
    plan["protocol"] = json!(protocol_name(protocol));
    plan["headers"] = headers;
    plan["credential"] = json!({"header": header, "scheme": scheme});
    plan["timeoutMilliseconds"] = json!(TIMEOUT_MILLISECONDS);
    Ok(plan)
}

/// `ai.providerProbe.plan`: one credential-free request that lists models or tests a model.
pub(crate) fn plan_command(payload: Value) -> Result<Value, AiError> {
    let request: PlanRequest = serde_json::from_value(payload).map_err(|_| invalid_payload())?;
    plan(
        parse_protocol(&request.protocol)?,
        &request.base_url,
        request.probe,
        request.model.as_deref(),
        request.page_token.as_deref(),
        request.allows_insecure_http,
        request.chat_token_limit_field,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DetectEndpoint {
    protocol: String,
    base_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DetectRequest {
    base_url: String,
    /// Optional per-protocol overrides already configured on the provider.
    #[serde(default)]
    endpoints: Vec<DetectEndpoint>,
    /// The model to try; without one, only the models list is asked for.
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    allows_insecure_http: bool,
    /// The Chat Completions limit field the host's provider reads; the candidate that
    /// tests `chatCompletions` sends it, as `ai.providerProbe.plan` does.
    #[serde(default = "default_chat_token_field")]
    chat_token_limit_field: ChatTokenField,
}

/// `ai.providerProbe.detect`: one request per protocol, in the order detection prefers.
///
/// With a model, each protocol tests it, which tells Responses from Chat Completions. Without
/// one, each lists models; both OpenAI protocols share that request, so Responses is left out
/// and named in `needsModel`. Each candidate also carries its normalized `baseUrl` for the
/// host to display and adopt.
pub(crate) fn detect_command(payload: Value) -> Result<Value, AiError> {
    let request: DetectRequest = serde_json::from_value(payload).map_err(|_| invalid_payload())?;
    let mut overrides = Vec::new();
    for entry in &request.endpoints {
        let protocol = parse_protocol(&entry.protocol)?;
        if overrides.iter().any(|(seen, _)| *seen == protocol) {
            return Err(invalid_payload());
        }
        overrides.push((protocol, entry.base_url.as_str()));
    }
    let model = request
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let mut candidates = Vec::new();
    let mut needs_model = Vec::new();
    for protocol in DETECTION_ORDER {
        let endpoint = overrides
            .iter()
            .find_map(|(seen, url)| (*seen == protocol).then_some(*url))
            .unwrap_or(&request.base_url);
        let normalized = base_url(endpoint, request.allows_insecure_http)?;
        let probe = match (model, protocol) {
            (Some(_), _) => Probe::TestModel,
            (None, WireProtocol::Responses) => {
                needs_model.push(protocol_name(protocol));
                continue;
            }
            (None, _) => Probe::ListModels,
        };
        let mut candidate = plan(
            protocol,
            endpoint,
            probe,
            model,
            None,
            request.allows_insecure_http,
            request.chat_token_limit_field,
        )?;
        candidate["baseUrl"] = json!(normalized.as_str().trim_end_matches('/'));
        candidates.push(candidate);
    }
    Ok(json!({"candidates": candidates, "needsModel": needs_model}))
}

// ---------------------------------------------------------------------------
// Decoding.

/// What came of one exchange; the names match the plugin probe categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Category {
    Ok,
    Unauthorized,
    NotFound,
    RateLimited,
    RequestRejected,
    ServerError,
    Redirected,
    InvalidResponse,
    ResponseTooLarge,
    Timeout,
    DnsFailed,
    ConnectFailed,
    TlsFailed,
    NoKey,
}

impl Category {
    /// The category of an HTTP answer that is not `2xx`.
    fn of_status(status: u16) -> Self {
        match status {
            300..=399 => Self::Redirected,
            401 | 403 => Self::Unauthorized,
            404 => Self::NotFound,
            429 => Self::RateLimited,
            400..=499 => Self::RequestRejected,
            _ => Self::ServerError,
        }
    }

    /// The categories a host reports for an exchange that produced no answer to decode.
    fn is_transport(self) -> bool {
        matches!(
            self,
            Self::ResponseTooLarge
                | Self::Timeout
                | Self::DnsFailed
                | Self::ConnectFailed
                | Self::TlsFailed
                | Self::NoKey
                | Self::Redirected
        )
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecodeRequest {
    protocol: String,
    probe: Probe,
    /// A failure the host met before it had an answer to decode.
    #[serde(default)]
    failure: Option<Category>,
    #[serde(default)]
    status: Option<u16>,
    /// The answer body as text, read within the plan's byte limit.
    #[serde(default)]
    body: Option<String>,
    /// Milliseconds from sending the request to the answer or the failure.
    #[serde(default)]
    duration_ms: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProbeResult {
    category: Category,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    duration_ms: u64,
}

/// One model a provider lists.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedModel {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context_window: Option<u64>,
}

/// The server's own error code: a short token, never its message.
fn error_code(body: &Value) -> Option<String> {
    let error = body.get("error")?;
    let candidates = [error.get("code"), error.get("type"), error.get("status")];
    candidates
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|code| {
            !code.is_empty()
                && code.len() <= MAX_CODE_BYTES
                && code
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .map(str::to_owned)
}

fn bounded_text(value: Option<&Value>, max: usize) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= max && !text.chars().any(char::is_control))
        .map(str::to_owned)
}

fn context_window(value: Option<&Value>) -> Option<u64> {
    value
        .and_then(Value::as_u64)
        .filter(|tokens| (1..=MAX_CONTEXT_WINDOW).contains(tokens))
}

/// The models of one list answer and the token of the next page, or `None` when the answer
/// is not the protocol's list.
fn listed_models(
    protocol: WireProtocol,
    body: &Value,
) -> Option<(Vec<ListedModel>, Option<String>)> {
    let (items, next) = match protocol {
        WireProtocol::Responses | WireProtocol::ChatCompletions => {
            (body.get("data")?.as_array()?, None)
        }
        WireProtocol::AnthropicMessages => {
            // Anthropic pages every list answer and types every entry; a bare `data`
            // array is also what an OpenAI-compatible gateway returns for the same
            // request, so it is not on its own evidence of this protocol.
            let has_more = body.get("has_more").and_then(Value::as_bool)?;
            let next = has_more
                .then(|| bounded_text(body.get("last_id"), MAX_PAGE_TOKEN_BYTES))
                .flatten();
            (body.get("data")?.as_array()?, next)
        }
        WireProtocol::GeminiGenerateContent => (
            body.get("models")?.as_array()?,
            bounded_text(body.get("nextPageToken"), MAX_PAGE_TOKEN_BYTES),
        ),
    };
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for item in items {
        if protocol == WireProtocol::AnthropicMessages
            && item.get("type").and_then(Value::as_str) != Some("model")
        {
            // An answer that does not type its entries is not Anthropic's model list.
            continue;
        }
        let model = match protocol {
            WireProtocol::GeminiGenerateContent => {
                let generates = item
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .is_none_or(|methods| methods.iter().any(|m| m == "generateContent"));
                if !generates {
                    continue;
                }
                let Some(name) = bounded_text(item.get("name"), MAX_MODEL_ID_BYTES) else {
                    continue;
                };
                ListedModel {
                    id: name.strip_prefix("models/").unwrap_or(&name).to_owned(),
                    name: bounded_text(item.get("displayName"), MAX_MODEL_NAME_BYTES),
                    context_window: context_window(item.get("inputTokenLimit")),
                }
            }
            _ => {
                let Some(id) = bounded_text(item.get("id"), MAX_MODEL_ID_BYTES) else {
                    continue;
                };
                let name = bounded_text(item.get("display_name"), MAX_MODEL_NAME_BYTES)
                    .or_else(|| bounded_text(item.get("name"), MAX_MODEL_NAME_BYTES))
                    .filter(|name| *name != id);
                let window = ["context_window", "context_length", "max_input_tokens"]
                    .into_iter()
                    .find_map(|field| context_window(item.get(field)));
                ListedModel {
                    id,
                    name,
                    context_window: window,
                }
            }
        };
        if check_model_id(&model.id).is_err() || !seen.insert(model.id.clone()) {
            continue;
        }
        models.push(model);
        if models.len() == MAX_MODELS {
            break;
        }
    }
    Some((models, next))
}

/// Whether a `2xx` test answer is what the protocol answers: a completion, even one cut
/// short by the output budget.
fn answers_test(protocol: WireProtocol, body: &Value) -> bool {
    match protocol {
        WireProtocol::Responses => body.get("output").is_some_and(Value::is_array),
        WireProtocol::ChatCompletions => body.get("choices").is_some_and(Value::is_array),
        WireProtocol::AnthropicMessages => body.get("content").is_some_and(Value::is_array),
        WireProtocol::GeminiGenerateContent => body.get("candidates").is_some_and(Value::is_array),
    }
}

/// `ai.providerProbe.decode`: the category of one exchange and, for a list, its models.
pub(crate) fn decode_command(payload: Value) -> Result<Value, AiError> {
    let request: DecodeRequest = serde_json::from_value(payload).map_err(|_| invalid_payload())?;
    let protocol = parse_protocol(&request.protocol)?;
    let duration_ms = request.duration_ms.min(TIMEOUT_MILLISECONDS * 2);
    let result = |category, status, code| ProbeResult {
        category,
        status,
        code,
        duration_ms,
    };
    if let Some(failure) = request.failure {
        if !failure.is_transport() {
            return Err(invalid_payload());
        }
        let status = request
            .status
            .filter(|_| matches!(failure, Category::Redirected | Category::ResponseTooLarge));
        return Ok(json!({"result": result(failure, status, None)}));
    }
    let status = request.status.ok_or_else(invalid_payload)?;
    if !(100..600).contains(&status) {
        return Err(invalid_payload());
    }
    let body: Option<Value> = request
        .body
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok());
    if !(200..300).contains(&status) {
        let category = Category::of_status(status);
        let code = body.as_ref().filter(|_| status >= 400).and_then(error_code);
        return Ok(json!({"result": result(category, Some(status), code)}));
    }
    let invalid_response =
        || json!({"result": result(Category::InvalidResponse, Some(status), None)});
    let Some(body) = body else {
        return Ok(invalid_response());
    };
    match request.probe {
        Probe::ListModels => match listed_models(protocol, &body) {
            Some((models, next)) => {
                let mut answer = json!({
                    "result": result(Category::Ok, Some(status), None),
                    "models": models,
                });
                if let Some(next) = next {
                    answer["nextPageToken"] = json!(next);
                }
                Ok(answer)
            }
            None => Ok(invalid_response()),
        },
        Probe::TestModel if answers_test(protocol, &body) => {
            Ok(json!({"result": result(Category::Ok, Some(status), None)}))
        }
        Probe::TestModel => Ok(invalid_response()),
    }
}

// ---------------------------------------------------------------------------
// Icons.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IconRequest {
    base_url: String,
    #[serde(default)]
    allows_insecure_http: bool,
}

/// `ai.providerProbe.iconCandidates`: where a provider's icon may be, most likely first.
///
/// An API host such as `api.example.com` rarely serves an icon, so the site the
/// registrable part names comes first. The host fetches them in order, only when the
/// user asks, and keeps the first image it accepts.
pub(crate) fn icon_candidates_command(payload: Value) -> Result<Value, AiError> {
    let request: IconRequest = serde_json::from_value(payload).map_err(|_| invalid_payload())?;
    let url = base_url(&request.base_url, request.allows_insecure_http)?;
    let host = url.host_str().ok_or_else(invalid_payload)?.to_owned();
    let scheme = url.scheme();
    let mut hosts = Vec::new();
    if let Some(site) = site_host(&host) {
        hosts.push(site);
    }
    hosts.push(host);
    hosts.dedup();
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let urls: Vec<String> = hosts
        .iter()
        .flat_map(|host| {
            let port = if url.host_str() == Some(host.as_str()) {
                port.as_str()
            } else {
                ""
            };
            ["/apple-touch-icon.png", "/favicon.ico"]
                .into_iter()
                .map(move |path| format!("{scheme}://{host}{port}{path}"))
        })
        .collect();
    Ok(json!({"urls": urls, "maximumResponseBytes": 256 * 1024, "timeoutMilliseconds": 10_000}))
}

/// The site an API host belongs to: `api.example.com` → `example.com`. An address, a
/// single-label host or one already two labels long has none.
fn site_host(host: &str) -> Option<String> {
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 3 {
        return None;
    }
    // A two-letter country code under a short second level (`example.co.uk`) keeps three.
    let keep = if labels[labels.len() - 1].len() == 2 && labels[labels.len() - 2].len() <= 3 {
        3
    } else {
        2
    };
    (labels.len() > keep).then(|| labels[labels.len() - keep..].join("."))
}

// ---------------------------------------------------------------------------
// Model families.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FamiliesRequest {
    models: Vec<String>,
}

/// How an ID orders within its family: its version numbers, then its date. `latest`
/// ranks above every date; no date ranks below.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    version: Vec<u64>,
    date: u64,
}

/// Splits a model ID into its family and rank. The family is the ID's word tokens, so
/// `claude-sonnet-4-5-20250929` and `claude-sonnet-4-20250514` share `claude-sonnet`
/// and the first ranks higher; a vendor prefix (`openai/`) stays part of the family.
fn family(id: &str) -> (String, Rank) {
    let (vendor, name) = match id.rsplit_once('/') {
        Some((vendor, name)) => (Some(vendor), name),
        None => (None, id),
    };
    let mut words = Vec::new();
    let mut version = Vec::new();
    let mut date = 0;
    let mut tokens = name
        .split(['-', '_', '.', ':', '@'])
        .filter(|token| !token.is_empty())
        .peekable();
    while let Some(token) = tokens.next() {
        if token.chars().all(|c| c.is_ascii_digit()) {
            // `2024-08-06` splits into three tokens; eight digits are one date.
            if token.len() == 4 && token.starts_with("20") {
                let mut text = token.to_owned();
                for _ in 0..2 {
                    match tokens.peek() {
                        Some(next)
                            if next.len() == 2 && next.chars().all(|c| c.is_ascii_digit()) =>
                        {
                            text.push_str(next);
                            tokens.next();
                        }
                        _ => break,
                    }
                }
                if text.len() == 8 {
                    date = text.parse().unwrap_or(0);
                    continue;
                }
            }
            if token.len() == 8 && token.starts_with("20") {
                date = token.parse().unwrap_or(0);
            } else {
                version.push(token.parse().unwrap_or(u64::MAX));
            }
        } else if token.eq_ignore_ascii_case("latest") {
            date = u64::MAX;
        } else {
            words.push(token.to_ascii_lowercase());
        }
    }
    let mut key = words.join("-");
    if let Some(vendor) = vendor {
        key = format!("{}/{key}", vendor.to_ascii_lowercase());
    }
    (key, Rank { version, date })
}

/// `ai.providerModels.families`: groups model IDs by family, newest first, for the
/// "latest of each family" filter. Families keep the order their first model had.
pub(crate) fn families_command(payload: Value) -> Result<Value, AiError> {
    let request: FamiliesRequest =
        serde_json::from_value(payload).map_err(|_| invalid_payload())?;
    if request.models.len() > MAX_MODELS {
        return Err(invalid_payload());
    }
    let mut groups: Vec<(String, Vec<(Rank, String)>)> = Vec::new();
    for id in request.models {
        check_model_id(&id)?;
        let (key, rank) = family(&id);
        match groups.iter_mut().find(|(family, _)| *family == key) {
            Some((_, members)) => members.push((rank, id)),
            None => groups.push((key, vec![(rank, id)])),
        }
    }
    let families: Vec<Value> = groups
        .into_iter()
        .map(|(key, mut members)| {
            members.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let models: Vec<String> = members.into_iter().map(|(_, id)| id).collect();
            json!({"family": key, "models": models})
        })
        .collect();
    Ok(json!({"families": families}))
}

#[cfg(test)]
pub(crate) fn family_for_test(id: &str) -> String {
    family(id).0
}
