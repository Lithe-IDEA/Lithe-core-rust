//! Reaching a provider over the network for the user
//! (`agentProviders.fetchModels` and `agentProviders.testConnection`).
//!
//! The plugin's `probe` function makes the request, not Core: the key is in
//! the CLI's configuration or the plugin's own credentials, and only the
//! plugin knows the wire protocol, its paths, how it carries the key and
//! what its answer looks like. Core has no HTTP client, and handing it the
//! key would read the key back out of the plugin. Core decides when a probe
//! happens and what it may reach, and checks what comes back:
//!
//! - Only a request the user started probes, only for a plugin granted
//!   `agents.configuration`, and only the probes its manifest declares.
//!   Nothing probes in the background.
//! - The provider is one the agent has, or one the user is adding; either
//!   way it has an `http` or `https` endpoint without a user, password,
//!   query or fragment, which is all the plugin may reach. A key and header
//!   values the user typed go to the plugin in memory and nowhere else.
//! - Core gives the plugin a time budget and a response size limit for the
//!   exchange, waits a little longer for the answer, and accepts only a
//!   result of the closed set of categories, an HTTP status that agrees
//!   with it, a server error code and the models listed. The answer has no
//!   field for text, so a server's message, which may quote a key, never
//!   reaches the host.
//! - Logs carry plugin and agent IDs, the probe, the category, the status,
//!   counts and codes, never an endpoint, a model, a header or a key.

use super::super::{
    agent_paths, configurable_agent, files_param, require_user, user_action_required,
};
use super::headers::{self, HeaderInput};
use super::{
    backend_unavailable, check_name, declaration, invalid_key, is_endpoint, is_environment_name,
    is_provider_id, is_token, not_declared, refusal, saved, ListKeptBy, Provider,
    ProvidersSnapshot, Secret, MAX_CONTEXT_WINDOW,
};
use crate::catalog::CatalogAgent;
use crate::{log_fields, Runtime};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

const PROBE_FORMAT: &str = "litheAgentProvidersProbe";

/// The plugin's budget for its whole exchange with the provider: resolving
/// the name, connecting, sending and reading the answer.
const EXCHANGE_MILLISECONDS: u64 = 20_000;
/// How long Core waits for the probe function, in milliseconds: the
/// exchange plus time to find the key and decode the answer.
const PROBE_TIMEOUT_MILLISECONDS: u64 = 30_000;
const PROBE_TIMEOUT: Duration = Duration::from_millis(PROBE_TIMEOUT_MILLISECONDS);
/// Largest answer body the plugin reads for a list of models. Some relays
/// describe every model they resell in it.
const MODELS_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
/// Largest answer body the plugin reads for a connection test, which needs
/// only the status and the server's error code.
const TEST_RESPONSE_BYTES: u64 = 64 * 1024;
/// Most models a list of models may hold.
const MAX_FETCHED_MODELS: usize = 2048;

/// One of the requests a `probe` function answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    /// Lists the models the provider serves.
    FetchModels,
    /// Sends the provider the smallest request its protocol takes.
    TestConnection,
}

impl Probe {
    /// The name the manifest declares and the plugin receives.
    fn name(self) -> &'static str {
        match self {
            Self::FetchModels => "fetchModels",
            Self::TestConnection => "testConnection",
        }
    }

    fn response_bytes(self) -> u64 {
        match self {
            Self::FetchModels => MODELS_RESPONSE_BYTES,
            Self::TestConnection => TEST_RESPONSE_BYTES,
        }
    }
}

// ---------------------------------------------------------------------------
// The request.

/// The provider a probe reaches, as the host names it: one the agent has,
/// by `id`, with any field the user changed, or one the user is adding.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProbeProvider {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    key_variable: Option<String>,
    /// The model to ask for in a connection test.
    #[serde(default)]
    model: Option<String>,
}

/// No `Debug`: it may carry a key and header values.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProbeRequest {
    agent: String,
    provider: ProbeProvider,
    /// A key the user typed; none uses the key the plugin keeps for an
    /// existing provider.
    #[serde(default)]
    key: Option<Secret>,
    /// The headers to send in place of the provider's.
    #[serde(default)]
    headers: Option<Vec<HeaderInput>>,
}

impl ProbeRequest {
    /// Whether the request carries anything of its own beyond naming a
    /// provider: changed fields, a key or headers.
    fn is_draft(&self) -> bool {
        let provider = &self.provider;
        provider.base_url.is_some()
            || provider.protocol.is_some()
            || provider.key_variable.is_some()
            || provider.model.is_some()
            || self.key.is_some()
            || self.headers.is_some()
    }

    /// The request's own fields; a bad endpoint, key and headers have their
    /// own codes.
    fn check(&self) -> Result<(), CoreError> {
        let provider = &self.provider;
        let invalid = provider.id.as_deref().is_some_and(|id| !is_provider_id(id))
            || provider.protocol.as_deref().is_some_and(|p| !is_token(p))
            || provider
                .key_variable
                .as_deref()
                .is_some_and(|name| !is_environment_name(name))
            || provider
                .model
                .as_deref()
                .is_some_and(|model| check_name(model, "model").is_err());
        if invalid {
            return Err(invalid_probe());
        }
        if provider
            .base_url
            .as_deref()
            .is_some_and(|url| !is_endpoint(url))
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentProviders.invalidEndpoint",
                "An endpoint is an http or https URL without a user, password, query or fragment.",
            ));
        }
        if self.key.as_ref().is_some_and(|key| !key.is_valid()) {
            return Err(invalid_key());
        }
        if let Some(headers) = &self.headers {
            headers::check_inputs(headers)?;
        }
        Ok(())
    }
}

/// The provider as the plugin receives it, after Core filled in what the
/// agent has: an endpoint always.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    base_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key_variable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
}

/// What the agent has for a provider ID: its fields and header names.
struct Existing {
    base_url: Option<String>,
    protocol: Option<String>,
    key_variable: Option<String>,
    model: Option<String>,
    header_names: Vec<String>,
}

impl Existing {
    fn reported(provider: &Provider) -> Self {
        Self {
            base_url: provider.base_url.clone(),
            protocol: provider.protocol.clone(),
            key_variable: provider.key_variable.clone(),
            model: provider.model.clone(),
            header_names: headers::names(provider).map(str::to_string).collect(),
        }
    }
}

/// Finds the provider `id` names: where Lithe keeps the list, a saved
/// provider first (the host knows the one in use by its saved ID), then a
/// provider the configuration holds.
fn existing(
    snapshot: &ProvidersSnapshot,
    saved: &[saved::SavedProvider],
    id: &str,
) -> Option<Existing> {
    if let Some(provider) = saved.iter().find(|provider| provider.id == id) {
        return Some(Existing {
            base_url: Some(provider.base_url.clone()),
            protocol: provider.protocol.clone(),
            key_variable: None,
            model: provider.model.clone(),
            header_names: Vec::new(),
        });
    }
    snapshot.find(id).map(Existing::reported)
}

/// The provider the plugin reaches and whether the agent has it. Refuses an
/// ID the agent does not have without an endpoint to reach instead, a
/// provider without an endpoint, and a header without a value the provider
/// does not have.
fn target(
    request: &ProbeRequest,
    snapshot: &ProvidersSnapshot,
    saved: &[saved::SavedProvider],
) -> Result<(Target, bool), CoreError> {
    let asked = &request.provider;
    let found = asked
        .id
        .as_deref()
        .and_then(|id| existing(snapshot, saved, id));
    if asked.id.is_some() && found.is_none() && asked.base_url.is_none() {
        return Err(refusal(
            ErrorCode::EntryNotFound,
            "agentProviders.unknownProvider",
            "The agent has no provider with this ID.",
        ));
    }
    let kept = found.as_ref();
    let pick = |given: &Option<String>, had: fn(&Existing) -> &Option<String>| {
        given.clone().or_else(|| kept.and_then(|e| had(e).clone()))
    };
    let Some(base_url) = pick(&asked.base_url, |e| &e.base_url) else {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agentProviders.noEndpoint",
            "The provider has no endpoint to reach; give a baseUrl.",
        ));
    };
    if let Some(headers) = &request.headers {
        headers::check_kept(
            headers,
            kept.into_iter()
                .flat_map(|e| e.header_names.iter().map(String::as_str)),
        )?;
    }
    let target = Target {
        id: asked.id.clone(),
        base_url,
        protocol: pick(&asked.protocol, |e| &e.protocol),
        key_variable: pick(&asked.key_variable, |e| &e.key_variable),
        model: pick(&asked.model, |e| &e.model),
    };
    Ok((target, found.is_some()))
}

// ---------------------------------------------------------------------------
// The answer.

/// What came of the exchange, one closed set for both probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Category {
    /// The provider answered as its protocol does.
    Ok,
    /// HTTP 401 or 403: the key was refused or has no access.
    Unauthorized,
    /// HTTP 404: nothing at that address, usually a wrong endpoint.
    NotFound,
    /// HTTP 429.
    RateLimited,
    /// Another HTTP 4xx, such as a model the provider does not serve.
    RequestRejected,
    /// HTTP 5xx.
    ServerError,
    /// HTTP 3xx, which the plugin does not follow.
    Redirected,
    /// A 2xx answer that is not what the protocol answers.
    InvalidResponse,
    /// The answer was larger than the plugin may read.
    ResponseTooLarge,
    /// No whole answer within the time budget.
    Timeout,
    /// The endpoint's host name did not resolve.
    DnsFailed,
    /// No connection could be made, directly or through a proxy.
    ConnectFailed,
    /// The TLS handshake or the certificate check failed.
    TlsFailed,
    /// The provider needs a key and the plugin has none; nothing was sent.
    NoKey,
    /// The plugin cannot make this probe for this provider, such as a
    /// protocol without a list of models; nothing was sent.
    Unsupported,
}

impl Category {
    fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unauthorized => "unauthorized",
            Self::NotFound => "notFound",
            Self::RateLimited => "rateLimited",
            Self::RequestRejected => "requestRejected",
            Self::ServerError => "serverError",
            Self::Redirected => "redirected",
            Self::InvalidResponse => "invalidResponse",
            Self::ResponseTooLarge => "responseTooLarge",
            Self::Timeout => "timeout",
            Self::DnsFailed => "dnsFailed",
            Self::ConnectFailed => "connectFailed",
            Self::TlsFailed => "tlsFailed",
            Self::NoKey => "noKey",
            Self::Unsupported => "unsupported",
        }
    }

    /// Whether `status` agrees with the category: the categories of an HTTP
    /// answer need its status in their range, `responseTooLarge` may have
    /// one, and the others have none.
    fn takes(self, status: Option<u16>) -> bool {
        match (self, status) {
            (Self::Ok | Self::InvalidResponse, Some(status)) => (200..300).contains(&status),
            (Self::Unauthorized, Some(status)) => status == 401 || status == 403,
            (Self::NotFound, Some(status)) => status == 404,
            (Self::RateLimited, Some(status)) => status == 429,
            (Self::RequestRejected, Some(status)) => {
                (400..500).contains(&status) && ![401, 403, 404, 429].contains(&status)
            }
            (Self::ServerError, Some(status)) => (500..600).contains(&status),
            (Self::Redirected, Some(status)) => (300..400).contains(&status),
            (Self::ResponseTooLarge, status) => {
                status.is_none_or(|status| (100..600).contains(&status))
            }
            (
                Self::Timeout
                | Self::DnsFailed
                | Self::ConnectFailed
                | Self::TlsFailed
                | Self::NoKey
                | Self::Unsupported,
                None,
            ) => true,
            _ => false,
        }
    }
}

/// The result of one probe as the plugin reports it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProbeResult {
    category: Category,
    /// The HTTP status of the provider's answer, when one came back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
    /// The provider's own error code from its answer, such as
    /// `invalid_api_key`; only with a status of 400 or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    /// Milliseconds from sending the request to the answer or the failure;
    /// 0 when nothing was sent.
    duration_ms: u64,
    /// The model a connection test asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
}

/// One model a provider lists.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FetchedModel {
    /// The model as the provider names it in a request.
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// How many tokens a prompt may hold, when the provider says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_window: Option<u64>,
}

/// The answer of a `probe` function.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProbeAnswer {
    format: String,
    version: u32,
    result: ProbeResult,
    /// The models the provider lists; only for `fetchModels` that went
    /// `ok`, and then always.
    #[serde(default)]
    models: Option<Vec<FetchedModel>>,
}

impl ProbeAnswer {
    fn check(&self, probe: Probe) -> Check {
        if self.format != PROBE_FORMAT || self.version != 0 {
            return Err("format".into());
        }
        let result = &self.result;
        if !result.category.takes(result.status) {
            return Err("result.status".into());
        }
        if result
            .code
            .as_deref()
            .is_some_and(|code| !is_token(code) || result.status.is_none_or(|status| status < 400))
        {
            return Err("result.code".into());
        }
        if result.duration_ms > PROBE_TIMEOUT_MILLISECONDS {
            return Err("result.durationMs".into());
        }
        if let Some(model) = &result.model {
            if probe != Probe::TestConnection {
                return Err("result.model".into());
            }
            check_name(model, "result.model")?;
        }
        let lists = probe == Probe::FetchModels && result.category == Category::Ok;
        match (&self.models, lists) {
            (None, false) => Ok(()),
            (Some(models), true) => check_fetched(models),
            _ => Err("models".into()),
        }
    }
}

type Check = Result<(), String>;

fn check_fetched(models: &[FetchedModel]) -> Check {
    if models.len() > MAX_FETCHED_MODELS {
        return Err("models".into());
    }
    let mut ids = BTreeSet::new();
    for (index, model) in models.iter().enumerate() {
        let field = format!("models[{index}]");
        check_name(&model.id, &format!("{field}.id"))?;
        if !ids.insert(model.id.as_str()) {
            return Err(format!("{field}.id"));
        }
        if let Some(name) = &model.name {
            check_name(name, &format!("{field}.name"))?;
        }
        if model
            .context_window
            .is_some_and(|tokens| tokens == 0 || tokens > MAX_CONTEXT_WINDOW)
        {
            return Err(format!("{field}.contextWindow"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Refusals.

fn invalid_probe() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentProviders.invalidProbe",
        "The probe's provider fields break the rules of a provider.",
    )
}

fn unsupported_probe() -> CoreError {
    refusal(
        ErrorCode::NotSupported,
        "agentProviders.unsupportedProbe",
        "The agent plugin does not declare this probe.",
    )
}

/// A refusal and, when the plugin's function call failed, the call's own
/// failure code for the log.
struct Refused {
    error: CoreError,
    call_code: Option<String>,
}

impl From<CoreError> for Refused {
    fn from(error: CoreError) -> Self {
        Self {
            error,
            call_code: None,
        }
    }
}

/// What a log token may hold: at most 64 bytes of ASCII letters, digits
/// and `._:/-$`. A call code that is not one is left out of the log.
fn log_token(code: &str) -> Option<&str> {
    (!code.is_empty()
        && code.len() <= 64
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/-$".contains(c)))
    .then_some(code)
}

// ---------------------------------------------------------------------------
// The commands.

/// The success of a probe, for the log.
struct Finished {
    category: Category,
    status: Option<u16>,
    models: Option<usize>,
    draft: bool,
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl super::super::Library {
    /// `agentProviders.fetchModels`: the models one provider serves, as the
    /// agent's plugin lists them from the provider for the user.
    pub fn fetch_models(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        self.probe_provider(runtime, Probe::FetchModels, payload)
    }

    /// `agentProviders.testConnection`: whether one provider answers the
    /// smallest request of its protocol, as the agent's plugin sends it for
    /// the user.
    pub fn test_connection(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        self.probe_provider(runtime, Probe::TestConnection, payload)
    }

    /// Asks the agent's plugin to reach one provider for the user.
    fn probe_provider(
        &self,
        runtime: &Runtime,
        probe: Probe,
        payload: Value,
    ) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        // The decoder's text could quote a key or a header value.
        let request: ProbeRequest = serde_json::from_value(payload).map_err(|_| {
            refusal(
                ErrorCode::InvalidRequest,
                "agents.invalidPayload",
                "The probe payload is not {agent, provider, key?, headers?}.",
            )
        })?;
        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let outcome = self.probe_checked(runtime, &agent, probe, &request);
        let mut fields = vec![
            ("plugin", json!(agent.plugin_id)),
            ("agent", json!(agent.agent.id)),
            ("probe", json!(probe.name())),
        ];
        match outcome {
            Ok((answer, finished)) => {
                fields.push(("category", json!(finished.category.name())));
                fields.push(("draft", json!(finished.draft)));
                fields.push(("duration_ms", json!(elapsed_ms(started))));
                if let Some(status) = finished.status {
                    fields.push(("status", json!(status)));
                }
                if let Some(models) = finished.models {
                    fields.push(("models", json!(models)));
                }
                log_fields("agent.providers.probe_finished", fields.into_iter());
                Ok(answer)
            }
            Err(refused) => {
                let reason = refused
                    .error
                    .details
                    .clone()
                    .unwrap_or_else(|| "agentProviders.probeFailed".into());
                fields.push(("reason", json!(reason)));
                if let Some(code) = refused.call_code.as_deref().and_then(log_token) {
                    fields.push(("call_code", json!(code)));
                }
                log_fields("agent.providers.probe_failed", fields.into_iter());
                Err(refused.error)
            }
        }
    }

    fn probe_checked(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        probe: Probe,
        request: &ProbeRequest,
    ) -> Result<(Value, Finished), Refused> {
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let function = declared
            .probe
            .as_deref()
            .filter(|_| declared.probes.iter().any(|name| name == probe.name()))
            .ok_or_else(unsupported_probe)?;
        request.check()?;

        let config = self.config()?;
        let paths = agent_paths(&config, configuration);
        let snapshot = self.read_and_remember(runtime, agent, &paths)?;
        let saved = match declared.list_kept_by {
            ListKeptBy::Lithe => saved::load(&config, &agent.record_key())?,
            ListKeptBy::Cli => Vec::new(),
        };
        let (target, existing) = target(request, &snapshot, &saved)?;

        let mut params = json!({
            "agentID": agent.agent.id,
            "files": files_param(&paths.files),
            "probe": probe.name(),
            "provider": target,
            "existing": existing,
            "timeoutMilliseconds": EXCHANGE_MILLISECONDS,
            "maximumResponseBytes": probe.response_bytes(),
        });
        if let Some(key) = &request.key {
            params["key"] = json!(key);
        }
        if let Some(headers) = &request.headers {
            params["headers"] = json!(headers);
        }
        let link = &*runtime.link;
        let backend = link
            .session_for(&agent.plugin_id, function, None)
            .ok_or_else(backend_unavailable)?;
        let answer = link
            .call(&backend, &agent.plugin_id, function, params, PROBE_TIMEOUT)
            .map_err(|failure| Refused {
                error: refusal(
                    ErrorCode::ProcessFailed,
                    "agentProviders.probeFailed",
                    "The agent plugin could not reach the provider for this probe.",
                ),
                call_code: Some(failure.code),
            })?;
        let invalid = || {
            refusal(
                ErrorCode::ParseFailed,
                "agentProviders.invalidProbeAnswer",
                "The agent plugin returned an invalid probe answer.",
            )
        };
        let answer: ProbeAnswer = serde_json::from_value(answer).map_err(|_| invalid())?;
        answer.check(probe).map_err(|_| invalid())?;

        let mut view = json!({ "agent": agent.record_key(), "result": answer.result });
        if let Some(models) = &answer.models {
            view["models"] = json!(models);
        }
        let finished = Finished {
            category: answer.result.category,
            status: answer.result.status,
            models: answer.models.as_ref().map(Vec::len),
            draft: request.is_draft(),
        };
        Ok((view, finished))
    }
}
