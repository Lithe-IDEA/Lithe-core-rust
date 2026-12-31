//! The plugin backend session: one process the host starts from the plugin's
//! manifest and talks to over stdio with the LSP base protocol. The SDK owns
//! everything Lithe manages uniformly -- the lifecycle, protocol negotiation,
//! cancellation, error codes, and the `lithe/*` namespace -- and leaves the
//! plugin free to decide what its handlers do.
//!
//! Contract: `contract/v1/README.md` ("Plugin backend", "Plugin functions",
//! and "Host services").

use crate::agents::{
    is_agent_notification, AgentFactory, AgentSession, AgentSessionHandle, AgentSessionStart,
    AgentWorkers,
};
use crate::build::{self, BuildContext};
use crate::channels::{self, Inboxes, PluginChannel};
use crate::diagnostics::{Diagnostics, OPERATIONS};
use crate::error::{
    cancelled_response, internal_response, response_error, sdk_codes, Cancelled, FunctionError,
    SdkError,
};
use crate::framing::{read_frame, write_frame, Frame};
use crate::host::{Channel, Credentials, Host, Outcome, Outgoing, WorkspaceContext};
use crate::panic_boundary::catch as catch_unwind;
use crate::protocol::{
    bounded_text, error_codes, is_command_id, is_function_id, is_parent_operation_id, methods,
    offers, BUILD_VERSION, FUNCTIONS_VERSION, KEYMAP_IMPORT_VERSION, LOGGING_VERSION,
    MAX_BUILD_RESULT_BYTES, MAX_FUNCTIONS, MAX_MESSAGE_BYTES, MAX_RESULT_BYTES,
    MAX_VCS_RESULT_BYTES, VCS_VERSION,
};
use crate::toolchains::{self, ToolchainQuery, ToolchainQueryError, ToolchainQueryResult};
use crate::vcs::{self, VcsContext, VcsHandler, VcsProvider, VcsRegistration};
use crate::view::{ScopedViewResult, ViewEvent, ViewResult};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Map, Value};
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, BufReader, Read, Write};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

type Handler = Arc<dyn Fn(Value, &Context) -> Result<Value, FunctionError> + Send + Sync>;
type BuildHandler = Arc<dyn Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync>;
type InitializeHook = Box<dyn FnMut(&mut Initialize) -> Result<(), FunctionError> + Send>;
type ReadyHook = Box<dyn FnOnce() -> Result<(), FunctionError> + Send>;
type ShutdownHook = Box<dyn FnMut() + Send>;
type CommandHandler =
    Arc<dyn Fn(&str, Option<WorkspaceContext>) -> Result<(), FunctionError> + Send + Sync>;
type NotificationHandler = Arc<dyn Fn(Value) -> Result<(), FunctionError> + Send + Sync>;
type ChannelHandler = Arc<dyn Fn(PluginChannel) -> Result<(), FunctionError> + Send + Sync>;
type PeersHandler = Arc<dyn Fn(&str) -> Result<(), FunctionError> + Send + Sync>;
type ToolchainHandler = Arc<
    dyn Fn(&ToolchainQuery, &Cancellation) -> Result<ToolchainQueryResult, ToolchainQueryError>
        + Send
        + Sync,
>;
type Answer = Result<Value, Value>;

fn success_response(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Host request for one selected shortcut source; also the operation its diagnostic facts name.
const KEYMAP_IMPORT_METHOD: &str = "lithe/keymap/import";

/// `Idle` → `Listening` → `Initializing` → `Ready` → `ShuttingDown` → `Exited`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    Listening,
    Initializing,
    Ready,
    ShuttingDown,
    Exited,
}

pub(crate) struct State {
    pub(crate) phase: Phase,
    pub(crate) functions: BTreeMap<String, Handler>,
    keymap_providers: BTreeMap<String, Handler>,
    selected_keymap_providers: BTreeSet<String>,
    toolchain_providers: BTreeMap<String, ToolchainHandler>,
    selected_toolchain_providers: BTreeSet<String>,
    /// The manifest's toolchain capability version; never upgraded by an offer.
    toolchain_provider_version: toolchains::ToolchainProviderVersion,
    /// Build-provider handlers, by wire method.
    build_handlers: BTreeMap<&'static str, BuildHandler>,
    /// The negotiated `litheBuild` version, when the backend has build
    /// handlers and the host offered one it speaks.
    build_version: Option<u64>,
    /// The one VCS provider, declared before the session starts.
    vcs: Option<VcsRegistration>,
    /// Whether the host offered the `litheVcs` version the SDK speaks.
    vcs_negotiated: bool,
    pub(crate) logging: bool,
    pub(crate) logging_ready: bool,
    pub(crate) early_diagnostics: Vec<Value>,
    quiet_success: std::collections::HashSet<String>,
    /// The negotiated plugin-function protocol version: `Some(0)` when the
    /// host offered it.
    functions_version: Option<u64>,
    /// Host UI language from `initialize.locale` once initialization commits.
    locale: Option<String>,
    /// Host requests being handled, by JSON-RPC ID.
    incoming: HashMap<String, Running>,
    /// Requests this backend sent to the host, by JSON-RPC ID.
    pub(crate) outgoing: HashMap<String, Outgoing>,
    pub(crate) channel: Channel,
}

struct Running {
    function_id: String,
    cancellation: Cancellation,
}

/// Everything handler threads share with the session. Locks are taken in the
/// order `registrations`, `capabilities`, `state`, `output`, never the other
/// way round.
pub(crate) struct Shared {
    name: String,
    pub(crate) state: Mutex<State>,
    output: Mutex<Option<Box<dyn Write + Send>>>,
    /// Serializes register/unregister so the host sees them in call order.
    registrations: Mutex<()>,
    pub(crate) next_request: AtomicU64,
    /// Signalled when a host-request slot frees or a waiting request must
    /// give up; waits on `state`.
    pub(crate) slots: Condvar,
    /// The session's `getCapabilities` answer.
    pub(crate) capabilities: Mutex<Option<Value>>,
    /// Channels to other plugins. Never held while another lock is taken.
    pub(crate) channels: Mutex<Inboxes>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The JSON-RPC ID as a map key; numbers and strings never collide.
fn request_key(id: &Value) -> String {
    id.to_string()
}

fn rpc_error(code: i64, message: impl Into<String>) -> Value {
    json!({ "code": code, "message": message.into() })
}

/// A plugin backend. Declare functions and hooks, then call
/// [`listen`](Self::listen).
///
/// ```no_run
/// use lithe_plugin_sdk::{Backend, PluginError};
/// use serde_json::json;
///
/// let mut backend = Backend::new("example-backend").version("1.0.0");
/// backend
///     .function("snapshot.refresh", |params, context| {
///         context.progress("Refreshing", Some(10));
///         let name = params["name"].as_str().ok_or_else(|| {
///             PluginError::new("example.invalidName", "\"name\" must be a string.")
///         })?;
///         Ok(json!({ "refreshed": name }))
///     })
///     .expect("a valid function ID");
/// std::process::exit(backend.listen());
/// ```
pub struct Backend {
    shared: Arc<Shared>,
    version: Option<String>,
    initialize_hooks: Vec<InitializeHook>,
    ready_hooks: Vec<ReadyHook>,
    shutdown_hooks: Vec<ShutdownHook>,
    commands: HashMap<String, CommandHandler>,
    contexts_changed: Option<NotificationHandler>,
    host_notifications: HashMap<String, NotificationHandler>,
    agent_sessions: Option<AgentFactory>,
    agent_workers: AgentWorkers,
    channel_opened: Option<ChannelHandler>,
    peers_changed: Option<PeersHandler>,
}

impl Backend {
    /// `name` is reported as `serverInfo.name` and prefixes log lines.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            shared: Arc::new(Shared {
                name: name.into(),
                state: Mutex::new(State {
                    phase: Phase::Idle,
                    functions: BTreeMap::new(),
                    keymap_providers: BTreeMap::new(),
                    selected_keymap_providers: BTreeSet::new(),
                    toolchain_providers: BTreeMap::new(),
                    selected_toolchain_providers: BTreeSet::new(),
                    toolchain_provider_version: toolchains::ToolchainProviderVersion::V0,
                    build_handlers: BTreeMap::new(),
                    build_version: None,
                    vcs: None,
                    vcs_negotiated: false,
                    logging: false,
                    logging_ready: false,
                    early_diagnostics: Vec::new(),
                    quiet_success: std::collections::HashSet::new(),
                    functions_version: None,
                    locale: None,
                    incoming: HashMap::new(),
                    outgoing: HashMap::new(),
                    channel: Channel::default(),
                }),
                output: Mutex::new(None),
                registrations: Mutex::new(()),
                next_request: AtomicU64::new(1),
                slots: Condvar::new(),
                capabilities: Mutex::new(None),
                channels: Mutex::default(),
            }),
            version: None,
            initialize_hooks: Vec::new(),
            ready_hooks: Vec::new(),
            shutdown_hooks: Vec::new(),
            commands: HashMap::new(),
            contexts_changed: None,
            host_notifications: HashMap::new(),
            agent_sessions: None,
            agent_workers: AgentWorkers::default(),
            channel_opened: None,
            peers_changed: None,
        }
    }

    /// Omits successful terminal diagnostics for a registered high-frequency operation.
    pub fn suppress_success_diagnostics(&mut self, operation: &str) -> Result<&mut Self, SdkError> {
        let mut state = lock(&self.shared.state);
        if !OPERATIONS.contains(&operation) && !state.functions.contains_key(operation) {
            return Err(SdkError::new(
                "sdk.logging.invalidOperation",
                "Suppress a registered operation.",
            ));
        }
        state.quiet_success.insert(operation.to_string());
        drop(state);
        Ok(self)
    }

    /// Reported as `serverInfo.version`.
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Declares a function offered from the start, in the `initialize`
    /// answer. To add one later, use [`BackendHandle::register_function`].
    ///
    /// Each call runs on a thread of its own, so a handler may block; it
    /// should stop early when its [`Context::cancellation`] fires.
    pub fn function<F>(&mut self, id: &str, handler: F) -> Result<&mut Self, SdkError>
    where
        F: Fn(Value, &Context) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        let mut state = lock(&self.shared.state);
        check_new_function(id, &state.functions)?;
        state.functions.insert(id.to_string(), Arc::new(handler));
        drop(state);
        Ok(self)
    }

    /// Declares the view function a tool window or settings region names in
    /// `view.function`: a plugin function whose params the SDK reads into a
    /// [`ViewEvent`] and whose [`ViewResult`] it answers. Params that are not
    /// a view event fail the call before the handler runs.
    pub fn view<F>(&mut self, id: &str, handler: F) -> Result<&mut Self, SdkError>
    where
        F: Fn(ViewEvent, &Context) -> Result<ViewResult, FunctionError> + Send + Sync + 'static,
    {
        self.function(id, move |params, context| {
            let event = ViewEvent::parse(&params)?;
            Ok(handler(event, context)?.into())
        })
    }

    /// Registers a view that decides on each tool-window close whether its
    /// backend may stop. Return [`ScopedViewResult::ReleaseBackend`] only after
    /// cleanup. The host may keep the backend running. A release hint on any
    /// other event or surface is ignored.
    pub fn scoped_view<F>(&mut self, id: &str, handler: F) -> Result<&mut Self, SdkError>
    where
        F: Fn(ViewEvent, &Context) -> Result<ScopedViewResult, FunctionError>
            + Send
            + Sync
            + 'static,
    {
        self.function(id, move |params, context| {
            let event = ViewEvent::parse(&params)?;
            let closing = event.kind == crate::view::ViewEventKind::Close
                && matches!(&event.surface, crate::view::ViewSurface::ToolWindow(_));
            match handler(event, context)? {
                ScopedViewResult::Keep(result) => Ok(result.into()),
                ScopedViewResult::ReleaseBackend if closing => Ok(json!({"releaseBackend": true})),
                ScopedViewResult::ReleaseBackend => Ok(ViewResult::Unchanged.into()),
            }
        })
    }

    /// Declares an independent typed shortcut import provider. Its handler
    /// receives an opaque snapshot, never a filesystem path; it can use the
    /// call-scoped host to list and read the explicitly selected inputs.
    pub fn keymap_import_provider<F>(&mut self, id: &str, handler: F) -> Result<&mut Self, SdkError>
    where
        F: Fn(KeymapImportRequest, &Context) -> Result<Value, FunctionError>
            + Send
            + Sync
            + 'static,
    {
        if !valid_keymap_provider_id(id) {
            return Err(SdkError::new(
                "sdk.keymap.invalidID",
                "Invalid shortcut import provider ID.",
            ));
        }
        let mut state = lock(&self.shared.state);
        if state.keymap_providers.contains_key(id) || state.keymap_providers.len() >= 8 {
            return Err(SdkError::new(
                "sdk.keymap.invalidRegistration",
                "Duplicate provider or provider limit exceeded.",
            ));
        }
        state.keymap_providers.insert(
            id.to_string(),
            Arc::new(move |params, context| {
                handler(
                    KeymapImportRequest {
                        provider_id: params["providerID"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        snapshot_id: params["snapshotID"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    },
                    context,
                )
            }),
        );
        drop(state);
        Ok(self)
    }

    /// Selects the manifest's `requires.toolchainProviders` version before listening.
    /// The default is [`toolchains::ToolchainProviderVersion::V0`]. A backend only
    /// negotiates this version; it does not downgrade or upgrade its error codes
    /// when a host offers a different version.
    pub fn toolchain_provider_version(self, version: toolchains::ToolchainProviderVersion) -> Self {
        lock(&self.shared.state).toolchain_provider_version = version;
        self
    }

    /// Registers a provider ID declared in the plugin manifest. The handler
    /// receives typed inputs and a cancellation token. The SDK echoes the
    /// query identity in the reply, while Core validates the returned facts.
    pub fn toolchain_provider<F>(&mut self, id: &str, handler: F) -> Result<&mut Self, SdkError>
    where
        F: Fn(&ToolchainQuery, &Cancellation) -> Result<ToolchainQueryResult, ToolchainQueryError>
            + Send
            + Sync
            + 'static,
    {
        if !toolchains::provider_id(id) {
            return Err(SdkError::new(
                "sdk.toolchain.invalidID",
                "Invalid toolchain provider ID.",
            ));
        }
        let mut state = lock(&self.shared.state);
        if state.toolchain_providers.contains_key(id)
            || state.toolchain_providers.len() >= toolchains::MAX_PROVIDERS
        {
            return Err(SdkError::new(
                "sdk.toolchain.invalidRegistration",
                "Duplicate provider or provider limit exceeded.",
            ));
        }
        state
            .toolchain_providers
            .insert(id.to_string(), Arc::new(handler));
        drop(state);
        Ok(self)
    }

    /// Answers `lithe/build/model` with the build model: projects,
    /// targets, and their facts. Return the plain document; the SDK adds its
    /// `format` (`litheBuildModel`) and `version`.
    ///
    /// A backend with any build handler negotiates `litheBuild` and becomes a
    /// build provider. Each request runs on a thread of its own; a later
    /// handler for the same request replaces the earlier one.
    pub fn build_model<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_MODEL, handler)
    }

    /// Answers `lithe/build/dependencies` with a `litheDependencies` document.
    pub fn build_dependencies<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_DEPENDENCIES, handler)
    }

    /// Answers `lithe/build/execute` for a task with `source: provider`:
    /// `{ exitCode, output }`, where `output` is the complete tool output.
    pub fn build_execute<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_EXECUTE, handler)
    }

    /// Answers `lithe/build/test` like [`build_execute`](Self::build_execute).
    pub fn build_test<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_TEST, handler)
    }

    /// Answers `lithe/build/discoverTests` with a `litheTestDiscovery` document.
    pub fn build_discover_tests<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_DISCOVER_TESTS, handler)
    }

    /// Answers `lithe/build/runEntrypoints` with a `litheRunEntrypoints`
    /// document. Only a host that negotiated `litheBuild` version 1 sends it.
    pub fn build_run_entrypoints<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_RUN_ENTRYPOINTS, handler)
    }

    /// Answers `lithe/build/prepareRun` with a portable launch plan:
    /// `{ executable: { kind, value }, arguments, workingDirectory,
    /// environment, placement? }`. Use [`crate::ProcessPlacement`] for the
    /// optional placement value.
    /// Named editor fields arrive in `params["launchOptions"]["environment"]`.
    /// Forward these values without including them in logs.
    pub fn build_prepare_run<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_PREPARE_RUN, handler)
    }

    /// Answers `lithe/build/prepareDebug` with exactly the native target facts
    /// `{ program, arguments, workingDirectory, environment }`; the adapter
    /// and its DAP arguments come from the manifest.
    pub fn build_prepare_debug<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        self.build(methods::BUILD_PREPARE_DEBUG, handler)
    }

    fn build<F>(&mut self, method: &'static str, handler: F) -> &mut Self
    where
        F: Fn(Value, &BuildContext) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        lock(&self.shared.state)
            .build_handlers
            .insert(method, Arc::new(handler));
        self
    }

    /// Declares the backend's one VCS provider (`litheVcs`). Core sends its
    /// `lithe/vcs/*` requests only when the manifest declares the same VCS
    /// ID under `vcsProviders` with this process as its launch. Declare it
    /// before [`listen`](Self::listen).
    pub fn vcs(&mut self, provider: VcsProvider) -> Result<&mut Self, SdkError> {
        let mut state = lock(&self.shared.state);
        if state.phase != Phase::Idle {
            return Err(SdkError::new(
                "sdk.vcs.lateDeclaration",
                "Declare the VCS provider before listen().",
            ));
        }
        if state.vcs.is_some() {
            return Err(SdkError::new(
                "sdk.vcs.duplicate",
                "A backend provides one VCS.",
            ));
        }
        state.vcs = Some(vcs::register(provider)?);
        drop(state);
        Ok(self)
    }

    /// Runs before the `initialize` answer. A hook may read the host's
    /// params and add functions; an error refuses `initialize`, mapped like
    /// a handler's.
    pub fn on_initialize<F>(&mut self, hook: F) -> &mut Self
    where
        F: FnMut(&mut Initialize) -> Result<(), FunctionError> + Send + 'static,
    {
        self.initialize_hooks.push(Box::new(hook));
        self
    }

    /// Runs once off the reader thread after the initialize answer and early logs.
    /// The hook can call negotiated host services through a captured backend handle.
    pub fn on_ready<F>(&mut self, hook: F) -> &mut Self
    where
        F: FnOnce() -> Result<(), FunctionError> + Send + 'static,
    {
        self.ready_hooks.push(Box::new(hook));
        self
    }

    /// Runs on `shutdown`, after running calls were cancelled.
    pub fn on_shutdown<F>(&mut self, hook: F) -> &mut Self
    where
        F: FnMut() + Send + 'static,
    {
        self.shutdown_hooks.push(Box::new(hook));
        self
    }

    /// Handles `lithe/host/commands/didRun` for one of the plugin's commands,
    /// with the workspace context the command ran in. It is an
    /// event: the host waits for no result, and a failure is only logged.
    /// Each run has a thread of its own. A later handler for the same ID
    /// replaces the earlier one.
    ///
    /// `command_id` is the command's ID from the manifest, 1-128 of
    /// `[a-z0-9.-]`.
    pub fn on_command<F>(&mut self, command_id: &str, handler: F) -> Result<&mut Self, SdkError>
    where
        F: Fn(&str, Option<WorkspaceContext>) -> Result<(), FunctionError> + Send + Sync + 'static,
    {
        if !is_command_id(command_id) {
            return Err(SdkError::new(
                "sdk.command.invalidID",
                format!("Command ID {command_id:?} must be 1-128 of [a-z0-9.-]."),
            ));
        }
        self.commands
            .insert(command_id.to_string(), Arc::new(handler));
        Ok(self)
    }

    /// Receives `{context, revision, values}` after `Workspace::watch_settings`.
    pub fn on_settings_changed<F>(&mut self, handler: F) -> Result<&mut Self, SdkError>
    where
        F: Fn(Value) -> Result<(), FunctionError> + Send + Sync + 'static,
    {
        self.on_host_notification(methods::SETTINGS_DID_CHANGE, handler)
    }

    /// Handles `lithe/host/workspace/didChangeContexts` with
    /// `{ revision }`; call `host().workspace().list_contexts()` for the
    /// contexts.
    pub fn on_contexts_changed<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Value) -> Result<(), FunctionError> + Send + Sync + 'static,
    {
        self.contexts_changed = Some(Arc::new(handler));
        self
    }

    /// Translates the native sessions of the plugin's agents (plan API-45).
    /// For each `lithe/host/agents/didStart`, `start` makes the session's
    /// [`AgentSession`] on a thread of the session's own, which then gets the
    /// session's `didOutput`, `didPrompt`, `didCancel`,
    /// `didDecidePermission`, `didSetConfigOption` and `didExit` one at a
    /// time, in the order Core
    /// sent them. When `start` fails, or a prompt fails, the SDK reports
    /// `turnEnded` with reason `failed` for the turn. A later registration
    /// replaces the earlier one.
    pub fn on_agent_sessions<F>(&mut self, start: F) -> &mut Self
    where
        F: Fn(
                AgentSessionStart,
                AgentSessionHandle,
            ) -> Result<Box<dyn AgentSession>, FunctionError>
            + Send
            + Sync
            + 'static,
    {
        self.agent_sessions = Some(Arc::new(start));
        self
    }

    /// Serves the channels other plugins open to this one. Each runs `handler`
    /// on a thread of its own; the channel closes when the handler has dropped
    /// it. Without a handler the SDK closes every channel at once.
    pub fn on_channel<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(PluginChannel) -> Result<(), FunctionError> + Send + Sync + 'static,
    {
        self.channel_opened = Some(Arc::new(handler));
        self
    }

    /// Runs when the plugins at the other side of one of this plugin's
    /// extension points changed, with the point; `host().channels().peers()`
    /// lists them.
    pub fn on_channel_peers_changed<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(&str) -> Result<(), FunctionError> + Send + Sync + 'static,
    {
        self.peers_changed = Some(Arc::new(handler));
        self
    }

    /// Handles a `lithe/host/*` notification a later host adds. Commands,
    /// context changes, subscription events, agent sessions and channels have
    /// their own APIs.
    pub fn on_host_notification<F>(
        &mut self,
        method: &str,
        handler: F,
    ) -> Result<&mut Self, SdkError>
    where
        F: Fn(Value) -> Result<(), FunctionError> + Send + Sync + 'static,
    {
        if !method.starts_with(methods::HOST_PREFIX) {
            return Err(SdkError::new(
                "sdk.method.invalid",
                format!("{method} is not a host notification."),
            ));
        }
        if [
            methods::DID_CHANGE_CONTEXTS,
            methods::SUBSCRIPTION_NOTIFY,
            methods::COMMAND_DID_RUN,
        ]
        .contains(&method)
        {
            return Err(SdkError::new(
                "sdk.method.reserved",
                format!("{method} is routed by the SDK; use on_command, on_contexts_changed, or Host::subscribe."),
            ));
        }
        if is_agent_notification(method) {
            return Err(SdkError::new(
                "sdk.method.reserved",
                format!("{method} is routed by the SDK; use on_agent_sessions."),
            ));
        }
        if channels::is_channel_notification(method) {
            return Err(SdkError::new(
                "sdk.method.reserved",
                format!(
                    "{method} is routed by the SDK; use on_channel or on_channel_peers_changed."
                ),
            ));
        }
        self.host_notifications
            .insert(method.to_string(), Arc::new(handler));
        Ok(self)
    }

    /// A handle for other threads: runtime registration, host services, and
    /// logging.
    pub fn handle(&self) -> BackendHandle {
        BackendHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Serves the host on stdin and stdout until it sends `exit` or closes
    /// stdin, and returns the process exit code. Stdout carries only
    /// protocol frames: on Unix the SDK moves the protocol to a duplicate of
    /// the stdout descriptor and points stdout at stderr, so a stray
    /// `println!`, in the plugin or a dependency, lands in the host's log
    /// instead of corrupting the stream.
    pub fn listen(self) -> i32 {
        let output = crate::stdio::protocol_output();
        self.serve(io::stdin().lock(), output)
    }

    /// Serves the host on the given streams; [`listen`](Self::listen) uses
    /// stdin and stdout.
    pub fn serve(mut self, input: impl Read, output: impl Write + Send + 'static) -> i32 {
        {
            let mut state = lock(&self.shared.state);
            state.phase = Phase::Listening;
            state.locale = None;
        }
        *lock(&self.shared.output) = Some(Box::new(output));
        let mut reader = BufReader::new(input);
        loop {
            match read_frame(&mut reader) {
                Ok(None) => {
                    let code = i32::from(self.shared.phase() != Phase::ShuttingDown);
                    return self.shared.finish(code);
                }
                Err(_) => {
                    self.handle().diagnostics().terminal(
                        "notification",
                        Some(&FunctionError::internal("framing_error")),
                        Instant::now(),
                    );
                    return self.shared.finish(1);
                }
                Ok(Some(Frame::Malformed)) => self.shared.respond(
                    &Value::Null,
                    Err(rpc_error(
                        error_codes::PARSE_ERROR,
                        "The message is not valid JSON.",
                    )),
                ),
                Ok(Some(Frame::Message(message))) => {
                    if let Some(code) = self.dispatch(message) {
                        return self.shared.finish(code);
                    }
                }
            }
        }
    }

    /// Handles one message; returns the exit code once the host sent `exit`.
    fn dispatch(&mut self, message: Value) -> Option<i32> {
        let Value::Object(message) = message else {
            // Valid JSON that is not a message object, such as `null` or a batch.
            self.shared.respond(
                &Value::Null,
                Err(rpc_error(
                    error_codes::INVALID_REQUEST,
                    "The message is not a JSON-RPC object.",
                )),
            );
            return None;
        };
        let id = message.get("id").filter(|id| !id.is_null()).cloned();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        match (message.get("method").and_then(Value::as_str), id) {
            (None, Some(id)) => {
                self.shared.settle_outgoing(&id, &message);
                None
            }
            (None, None) => None,
            (Some(method), Some(id)) => {
                self.handle_request(id, method, params);
                None
            }
            (Some(method), None) => self.handle_notification(method, &params),
        }
    }

    fn handle_request(&mut self, id: Value, method: &str, params: Value) {
        match method {
            methods::INITIALIZE => self.initialize(id, params),
            methods::SHUTDOWN => self.shutdown(id),
            _ => match self.shared.phase() {
                Phase::Ready if method == methods::FUNCTION_INVOKE => {
                    Shared::invoke(&self.shared, id, &params)
                }
                Phase::Ready if method == KEYMAP_IMPORT_METHOD => {
                    Shared::invoke_keymap(&self.shared, id, &params)
                }
                Phase::Ready if method == toolchains::METHOD => {
                    Shared::invoke_toolchain(&self.shared, id, params)
                }
                Phase::Ready if method.starts_with(methods::VCS_PREFIX) => {
                    match self.shared.vcs_handler(method) {
                        Some(handler) => {
                            Shared::invoke_vcs(&self.shared, id, method, params, handler)
                        }
                        None => self.shared.respond(
                            &id,
                            Err(rpc_error(
                                error_codes::METHOD_NOT_FOUND,
                                "Unsupported method.",
                            )),
                        ),
                    }
                }
                Phase::Ready => match self.shared.build_handler(method) {
                    Some(handler) => {
                        Shared::invoke_build(&self.shared, id, method, params, handler)
                    }
                    None => self.shared.respond(
                        &id,
                        Err(rpc_error(
                            error_codes::METHOD_NOT_FOUND,
                            "Unsupported method.",
                        )),
                    ),
                },
                Phase::Idle | Phase::Listening | Phase::Initializing => self.shared.respond(
                    &id,
                    Err(rpc_error(
                        error_codes::SERVER_NOT_INITIALIZED,
                        "The backend is not initialized.",
                    )),
                ),
                Phase::ShuttingDown | Phase::Exited => self.shared.respond(
                    &id,
                    Err(rpc_error(
                        error_codes::INVALID_REQUEST,
                        "The backend is shutting down.",
                    )),
                ),
            },
        }
    }

    fn handle_notification(&mut self, method: &str, params: &Value) -> Option<i32> {
        match method {
            methods::EXIT => Some(i32::from(self.shared.phase() != Phase::ShuttingDown)),
            methods::CANCEL_REQUEST => {
                let key = request_key(&params["id"]);
                let running = lock(&self.shared.state)
                    .incoming
                    .get(&key)
                    .map(|running| running.cancellation.clone());
                if let Some(cancellation) = running {
                    cancellation.cancel();
                }
                None
            }
            method if method.starts_with(methods::HOST_PREFIX) => {
                self.host_notification(method, params);
                None
            }
            // `initialized` and anything else a plugin backend is not sent.
            _ => None,
        }
    }

    /// Routes a host notification. Core checked its shape and the session's
    /// grant; one this SDK does not know is ignored, as the contract asks.
    fn host_notification(&self, method: &str, params: &Value) {
        if self.shared.functions_version().is_none() || !params.is_object() {
            return;
        }
        match method {
            methods::SUBSCRIPTION_NOTIFY => self.shared.deliver(params),
            method if is_agent_notification(method) => {
                self.agent_workers
                    .route(&self.shared, self.agent_sessions.as_ref(), method, params)
            }
            methods::CHANNELS_DID_RECEIVE | methods::CHANNELS_DID_CLOSE => {
                channels::route(&self.shared, method, params)
            }
            methods::CHANNELS_DID_OPEN => self.channel_opened(method, params),
            methods::CHANNELS_DID_CHANGE_PEERS => {
                if let Some(handler) = self.peers_changed.clone() {
                    let point = params["point"].as_str().unwrap_or_default().to_string();
                    self.shared.notify_handler(method, move || handler(&point));
                }
            }
            methods::COMMAND_DID_RUN => {
                let command_id = params["commandID"].as_str().unwrap_or_default();
                let Some(handler) = self.commands.get(command_id).cloned() else {
                    return self.shared.failed("notification", "command_unhandled");
                };
                let command_id = command_id.to_string();
                let context = WorkspaceContext::from_reference(&params["context"]);
                self.shared
                    .notify_handler(method, move || handler(&command_id, context));
            }
            _ => {
                let handler = if method == methods::DID_CHANGE_CONTEXTS {
                    self.contexts_changed.as_ref()
                } else {
                    self.host_notifications.get(method)
                };
                if let Some(handler) = handler.cloned() {
                    let params = params.clone();
                    self.shared.notify_handler(method, move || handler(params));
                }
            }
        }
    }

    /// Hands a channel to its handler. The channel is claimed here, on the
    /// reader thread, so its first text cannot overtake it.
    fn channel_opened(&self, method: &str, params: &Value) {
        let Some(channel) = channels::opened(&self.shared, params) else {
            return;
        };
        match self.channel_opened.clone() {
            Some(handler) => self.shared.notify_handler(method, move || handler(channel)),
            // Dropping the channel closes it.
            None => self.shared.failed("notification", "channel_unhandled"),
        }
    }

    fn initialize(&mut self, id: Value, params: Value) {
        {
            let mut state = lock(&self.shared.state);
            if state.phase != Phase::Listening {
                drop(state);
                return self.shared.respond(
                    &id,
                    Err(rpc_error(
                        error_codes::INVALID_REQUEST,
                        "initialize was already received.",
                    )),
                );
            }
            state.phase = Phase::Initializing;
        }
        let keymap_offer = params
            .pointer("/capabilities/experimental/litheKeymapImport")
            .cloned();
        let toolchain_offer = params
            .pointer("/capabilities/experimental/litheToolchains")
            .cloned();
        let logging = offers(
            params.pointer("/capabilities/experimental/litheLogging"),
            LOGGING_VERSION,
        );
        lock(&self.shared.state).logging = logging;
        lock(&self.shared.state).logging_ready = false;
        lock(&self.shared.state).early_diagnostics.clear();
        if !logging {
            lock(&self.shared.state).phase = Phase::Listening;
            return self.shared.respond(
                &id,
                Err(rpc_error(
                    error_codes::INVALID_REQUEST,
                    format!("The backend requires litheLogging version {LOGGING_VERSION}."),
                )),
            );
        }
        let functions_version = offers(
            params.pointer("/capabilities/experimental/litheFunctions"),
            FUNCTIONS_VERSION,
        )
        .then_some(FUNCTIONS_VERSION);
        // The newest build version the host offers; each one adds to the one before.
        let build_offer = params.pointer("/capabilities/experimental/litheBuild");
        let build_version = (!lock(&self.shared.state).build_handlers.is_empty())
            .then(|| {
                (0..=BUILD_VERSION)
                    .rev()
                    .find(|version| offers(build_offer, *version))
            })
            .flatten();
        let has_vcs = lock(&self.shared.state).vcs.is_some();
        let vcs_negotiated = has_vcs
            && offers(
                params.pointer("/capabilities/experimental/litheVcs"),
                VCS_VERSION,
            );
        let locale = params
            .get("locale")
            .and_then(Value::as_str)
            .filter(|locale| !locale.is_empty())
            .map(str::to_owned);
        let mut initialize = Initialize {
            params,
            locale,
            functions_version,
            build_version,
            existing: lock(&self.shared.state).functions.keys().cloned().collect(),
            added: BTreeMap::new(),
        };
        for hook in &mut self.initialize_hooks {
            let outcome = catch_unwind(AssertUnwindSafe(|| hook(&mut initialize)));
            let error = match outcome {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => response_error(&error),
                Err(_) => internal_response(),
            };
            lock(&self.shared.state).phase = Phase::Listening;
            return self.shared.respond(&id, Err(error));
        }

        // The state stays locked until the answer is written, so a function
        // registered from another thread cannot overtake it.
        let mut state = lock(&self.shared.state);
        state.functions.extend(initialize.added);
        state.functions_version = functions_version;
        state.build_version = build_version;
        state.vcs_negotiated = vcs_negotiated;
        let mut experimental = Map::new();
        experimental.insert("litheLogging".into(), json!({ "version": LOGGING_VERSION }));
        if let Some(version) = build_version {
            experimental.insert("litheBuild".into(), json!({ "version": version }));
        }
        if let Some(registration) = state.vcs.as_ref().filter(|_| vcs_negotiated) {
            experimental.insert(
                "litheVcs".into(),
                json!({
                    "version": VCS_VERSION,
                    "vcs": registration.id,
                    "capabilities": registration.capabilities,
                }),
            );
        } else if has_vcs && state.early_diagnostics.len() < 8 {
            // The answer is not written yet, so the fact waits like any
            // early diagnostic.
            state.early_diagnostics.push(json!({
                "kind": "degraded",
                "operation": "initialize",
                "code": "vcs_unavailable",
            }));
        }
        if let Some(offer) = keymap_offer {
            if offers(Some(&offer), KEYMAP_IMPORT_VERSION) {
                if let Some(providers) = offer
                    .get("providers")
                    .and_then(Value::as_array)
                    .filter(|ids| ids.len() <= 8)
                {
                    state.selected_keymap_providers = providers
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|id| state.keymap_providers.contains_key(*id))
                        .map(str::to_string)
                        .collect();
                    if !state.selected_keymap_providers.is_empty() {
                        experimental.insert(
                            "litheKeymapImport".into(),
                            json!({
                                "version": KEYMAP_IMPORT_VERSION,
                                "providers": state.selected_keymap_providers,
                            }),
                        );
                    }
                }
            }
        }
        if let Some(offer) = toolchain_offer
            .filter(|offer| offers(Some(offer), state.toolchain_provider_version.number()))
        {
            if let Some(providers) = offer["providers"]
                .as_array()
                .filter(|ids| ids.len() <= toolchains::MAX_PROVIDERS)
            {
                state.selected_toolchain_providers = providers
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|id| state.toolchain_providers.contains_key(*id))
                    .map(str::to_string)
                    .collect();
                if !state.selected_toolchain_providers.is_empty() {
                    experimental.insert(
                        toolchains::CAPABILITY.into(),
                        json!({"version": state.toolchain_provider_version.number(), "providers": state.selected_toolchain_providers}),
                    );
                }
            }
        }
        match functions_version {
            Some(version) => {
                let functions: Vec<_> = state
                    .functions
                    .keys()
                    .map(|id| json!({ "id": id }))
                    .collect();
                experimental.insert(
                    "litheFunctions".into(),
                    json!({ "version": version, "functions": functions }),
                );
            }
            None if !state.functions.is_empty() => {}
            None => {}
        }
        let mut server_info = json!({ "name": self.shared.name });
        if let Some(version) = &self.version {
            server_info["version"] = json!(version);
        }
        state.phase = Phase::Ready;
        state.locale = initialize.locale;
        self.shared.respond(
            &id,
            Ok(json!({ "capabilities": { "experimental": experimental }, "serverInfo": server_info })),
        );
        state.logging_ready = true;
        let early = std::mem::take(&mut state.early_diagnostics);
        drop(state);
        for params in early {
            self.shared
                .write(&json!({"jsonrpc":"2.0", "method":"lithe/log", "params":params}));
        }
        for hook in self.ready_hooks.drain(..) {
            let shared = Arc::clone(&self.shared);
            self.shared.notify_handler("ready", move || {
                if shared.phase() == Phase::Ready && lock(&shared.output).is_some() {
                    hook()?;
                }
                Ok(())
            });
        }
    }

    fn shutdown(&mut self, id: Value) {
        let running = {
            let mut state = lock(&self.shared.state);
            if !matches!(
                state.phase,
                Phase::Listening | Phase::Initializing | Phase::Ready
            ) {
                drop(state);
                return self.shared.respond(
                    &id,
                    Err(rpc_error(
                        error_codes::INVALID_REQUEST,
                        "shutdown was already received.",
                    )),
                );
            }
            state.phase = Phase::ShuttingDown;
            state.running_cancellations()
        };
        running.iter().for_each(Cancellation::cancel);
        for hook in &mut self.shutdown_hooks {
            if catch_unwind(AssertUnwindSafe(&mut *hook)).is_err() {
                self.shared.failed("shutdown", "panic");
            }
        }
        self.shared.respond(&id, Ok(Value::Null));
    }
}

impl State {
    fn running_cancellations(&self) -> Vec<Cancellation> {
        self.incoming
            .values()
            .map(|running| running.cancellation.clone())
            .collect()
    }

    fn require_functions(&self) -> Result<(), SdkError> {
        if self.phase == Phase::Exited {
            Err(SdkError::new(
                sdk_codes::SESSION_CLOSED,
                "The session ended.",
            ))
        } else if self.phase == Phase::Ready && self.functions_version.is_some() {
            Ok(())
        } else {
            Err(SdkError::new(
                "sdk.functions.unavailable",
                "The host has not negotiated plugin functions.",
            ))
        }
    }
}

impl Shared {
    fn phase(&self) -> Phase {
        lock(&self.state).phase
    }

    pub(crate) fn functions_version(&self) -> Option<u64> {
        lock(&self.state).functions_version
    }

    pub(crate) fn failed(&self, operation: &str, code: &str) {
        self.write(
            &json!({ "jsonrpc": "2.0", "method": "lithe/log", "params": {
                "kind": "operationFailed", "operation": operation, "code": code, "durationMs": 0
            }}),
        );
    }

    fn finish(&self, code: i32) -> i32 {
        let running = {
            let mut state = lock(&self.state);
            state.phase = Phase::Exited;
            state.locale = None;
            self.close_channel(&mut state);
            state.running_cancellations()
        };
        running.iter().for_each(Cancellation::cancel);
        lock(&self.channels).end_all();
        *lock(&self.output) = None;
        code
    }

    /// Runs a notification handler off the reader thread; a failure is
    /// logged.
    fn notify_handler(
        self: &Arc<Self>,
        method: &str,
        handler: impl FnOnce() -> Result<(), FunctionError> + Send + 'static,
    ) {
        let shared = Arc::clone(self);
        let method = method.to_string();
        let spawned = thread::Builder::new()
            .name(format!("lithe-notification-{method}"))
            .spawn(move || match catch_unwind(AssertUnwindSafe(handler)) {
                Ok(Ok(())) => {}
                Ok(Err(FunctionError::Cancelled)) => {}
                Ok(Err(error)) => shared.failed("notification", failure_kind(&error)),
                Err(_) => shared.failed("notification", "panic"),
            });
        if spawned.is_err() {
            self.failed("notification", "worker_start_failed");
        }
    }

    pub(crate) fn write(&self, message: &Value) {
        let mut output = lock(&self.output);
        let Some(writer) = output.as_mut() else {
            return;
        };
        if write_frame(writer.as_mut(), message).is_err() {
            // Every later write would fail the same way.
            *output = None;
            drop(output);
            // The protocol pipe is gone; the host owns the process terminal fact.
        }
    }

    fn respond(&self, id: &Value, answer: Answer) {
        self.write(&match answer {
            Ok(result) => success_response(id, result),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        });
    }

    fn invoke_keymap(shared: &Arc<Self>, id: Value, params: &Value) {
        let provider = params
            .get("providerID")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let snapshot = params
            .get("snapshotID")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if params.as_object().is_none_or(|object| object.len() != 2)
            || !valid_keymap_provider_id(provider)
            || !valid_snapshot_id(snapshot)
        {
            return shared.respond(
                &id,
                Err(rpc_error(
                    error_codes::INVALID_PARAMS,
                    "Invalid shortcut import request.",
                )),
            );
        }
        let call_id = format!("keymap:{provider}");
        let key = request_key(&id);
        let cancellation = Cancellation::new();
        let handler = {
            let mut state = lock(&shared.state);
            let handler = state
                .selected_keymap_providers
                .contains(provider)
                .then(|| state.keymap_providers.get(provider).cloned())
                .flatten();
            if handler.is_some() {
                state.incoming.insert(
                    key.clone(),
                    Running {
                        function_id: call_id.clone(),
                        cancellation: cancellation.clone(),
                    },
                );
            }
            handler
        };
        let Some(handler) = handler else {
            return shared.respond(
                &id,
                Err(rpc_error(
                    error_codes::INVALID_PARAMS,
                    "Shortcut import provider was not negotiated.",
                )),
            );
        };
        let worker = Arc::clone(shared);
        let call_params = params.clone();
        let thread_key = key.clone();
        let thread_id = id.clone();
        let spawned = thread::Builder::new()
            .name("lithe-keymap-import".into())
            .spawn(move || {
                let ended = Cancellation::new();
                let diagnostic_operation_id =
                    crate::diagnostics::request_operation_id(&Value::Null, &thread_id);
                let context = Context {
                    shared: Arc::clone(&worker),
                    function_id: call_id,
                    operation_id: Value::Null,
                    diagnostic_operation_id,
                    host: Host::new(
                        Arc::clone(&worker),
                        vec![cancellation.clone(), ended.clone()],
                    ),
                    cancellation,
                    workspace_context: None,
                    caller: None,
                    reporting: AtomicBool::new(false),
                    quiet_success: AtomicBool::new(false),
                };
                let started = Instant::now();
                let outcome = catch_unwind(AssertUnwindSafe(|| handler(call_params, &context)));
                ended.cancel();
                // Facts name the wire method Core registered, not the per-provider call id.
                let answer = worker.function_answer(
                    &context,
                    KEYMAP_IMPORT_METHOD,
                    outcome,
                    started,
                    MAX_RESULT_BYTES,
                );
                lock(&worker.state).incoming.remove(&thread_key);
                worker.respond(&thread_id, answer);
            });
        if spawned.is_err() {
            lock(&shared.state).incoming.remove(&key);
            shared.failed(KEYMAP_IMPORT_METHOD, "worker_start_failed");
            shared.respond(&id, Err(internal_response()));
        }
    }

    fn invoke_toolchain(shared: &Arc<Self>, id: Value, params: Value) {
        let version = lock(&shared.state).toolchain_provider_version;
        let query = match ToolchainQuery::parse(&params) {
            Ok(query) => query,
            Err(error) => {
                return shared.respond(
                    &id,
                    Err(error.response(
                        params["operationID"].as_str().unwrap_or_default(),
                        params["providerID"].as_str().unwrap_or_default(),
                        version,
                    )),
                );
            }
        };
        let key = request_key(&id);
        let cancellation = Cancellation::new();
        let handler = {
            let mut state = lock(&shared.state);
            let handler = if !state
                .selected_toolchain_providers
                .contains(&query.provider_id)
            {
                Err(ToolchainQueryError::MethodUnavailable)
            } else if state.incoming.contains_key(&key) {
                Err(ToolchainQueryError::InvalidParams)
            } else {
                let active = state
                    .incoming
                    .values()
                    .filter(|call| call.function_id == toolchains::METHOD)
                    .count();
                if active >= toolchains::MAX_RUNNING_QUERIES {
                    Err(ToolchainQueryError::LimitExceeded)
                } else {
                    Ok(Arc::clone(&state.toolchain_providers[&query.provider_id]))
                }
            };
            if handler.is_ok() {
                state.incoming.insert(
                    key.clone(),
                    Running {
                        function_id: toolchains::METHOD.to_string(),
                        cancellation: cancellation.clone(),
                    },
                );
            }
            handler
        };
        let handler = match handler {
            Ok(handler) => handler,
            Err(error) => {
                return shared.respond(
                    &id,
                    Err(error.response(&query.operation_id, &query.provider_id, version)),
                )
            }
        };

        let operation = query.operation_id.clone();
        let provider = query.provider_id.clone();
        let worker = Arc::clone(shared);
        let thread_id = id.clone();
        let thread_key = key.clone();
        let spawned = thread::Builder::new()
            .name("lithe-toolchain-query".into())
            .spawn(move || {
                let outcome = catch_unwind(AssertUnwindSafe(|| handler(&query, &cancellation)))
                    .unwrap_or(Err(ToolchainQueryError::ProviderUnavailable))
                    .and_then(|facts| query.answer(facts))
                    .and_then(|result| {
                        // Core counts the complete response, including its JSON-RPC ID.
                        let response = success_response(&thread_id, result);
                        if serde_json::to_vec(&response).map_or(usize::MAX, |bytes| bytes.len())
                            > toolchains::MAX_REPLY_BYTES
                        {
                            Err(ToolchainQueryError::LimitExceeded)
                        } else {
                            Ok(response)
                        }
                    });
                lock(&worker.state).incoming.remove(&thread_key);
                match cancellation
                    .check()
                    .map_err(ToolchainQueryError::from)
                    .and(outcome)
                {
                    Ok(response) => worker.write(&response),
                    Err(error) => worker.respond(
                        &thread_id,
                        Err(error.response(&query.operation_id, &query.provider_id, version)),
                    ),
                }
            });
        if spawned.is_err() {
            lock(&shared.state).incoming.remove(&key);
            shared.respond(
                &id,
                Err(ToolchainQueryError::ProviderUnavailable
                    .response(&operation, &provider, version)),
            );
        }
    }

    fn invoke(shared: &Arc<Self>, id: Value, params: &Value) {
        let function_id = params["functionID"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let operation_id = params["operationID"].clone();
        // What nested cross-plugin calls name as the call they belong to.
        let parent_operation = operation_id
            .as_str()
            .filter(|operation| is_parent_operation_id(operation))
            .map(str::to_string);
        let call_params = match params.get("params") {
            None | Some(Value::Null) => json!({}),
            Some(params) => params.clone(),
        };
        let key = request_key(&id);
        let cancellation = Cancellation::new();
        let handler = {
            let mut state = lock(&shared.state);
            let workspace_context = state
                .functions_version
                .and_then(|_| WorkspaceContext::from_reference(&params["context"]));
            let caller = state
                .functions_version
                .and_then(|_| Caller::from_value(&params["caller"]));
            let handler = state
                .functions_version
                .and_then(|_| state.functions.get(&function_id).cloned());
            if handler.is_some() {
                state.incoming.insert(
                    key.clone(),
                    Running {
                        function_id: function_id.clone(),
                        cancellation: cancellation.clone(),
                    },
                );
            }
            handler.map(|handler| (handler, workspace_context, caller))
        };
        let Some((handler, workspace_context, caller)) = handler else {
            return shared.respond(
                &id,
                Err(rpc_error(
                    error_codes::INVALID_PARAMS,
                    "The requested function is not registered.",
                )),
            );
        };
        let worker = Arc::clone(shared);
        let thread_key = key.clone();
        let thread_id = id.clone();
        let spawned = thread::Builder::new()
            .name(format!("lithe-function-{function_id}"))
            .spawn(move || {
                // Ends host requests the call left behind, on clones of its host.
                let ended = Cancellation::new();
                let diagnostic_operation_id =
                    crate::diagnostics::request_operation_id(&operation_id, &thread_id);
                let context = Context {
                    shared: Arc::clone(&worker),
                    function_id,
                    operation_id,
                    diagnostic_operation_id,
                    host: Host::new(
                        Arc::clone(&worker),
                        vec![cancellation.clone(), ended.clone()],
                    )
                    .with_parent_operation(parent_operation),
                    cancellation,
                    workspace_context,
                    caller,
                    reporting: AtomicBool::new(true),
                    quiet_success: AtomicBool::new(false),
                };
                let started = Instant::now();
                let outcome = catch_unwind(AssertUnwindSafe(|| handler(call_params, &context)));
                context.reporting.store(false, Ordering::SeqCst);
                ended.cancel();
                let answer = worker.function_answer(
                    &context,
                    &context.function_id,
                    outcome,
                    started,
                    MAX_RESULT_BYTES,
                );
                lock(&worker.state).incoming.remove(&thread_key);
                worker.respond(&thread_id, answer);
            });
        if spawned.is_err() {
            lock(&shared.state).incoming.remove(&key);
            shared.failed("function-call", "worker_start_failed");
            shared.respond(&id, Err(internal_response()));
        }
    }

    /// The handler for a build request, when the session negotiated a
    /// `litheBuild` version that has it.
    fn build_handler(&self, method: &str) -> Option<BuildHandler> {
        let state = lock(&self.state);
        let version = state.build_version?;
        (version >= build::introduced_in(method))
            .then(|| state.build_handlers.get(method).cloned())
            .flatten()
    }

    /// The handler for a VCS request, when the session negotiated `litheVcs`.
    fn vcs_handler(&self, method: &str) -> Option<VcsHandler> {
        let state = lock(&self.state);
        if !state.vcs_negotiated {
            return None;
        }
        state.vcs.as_ref()?.handlers.get(method).cloned()
    }

    /// One `lithe/vcs/*` request, on a thread of its own, answered like a
    /// function call: its terminal fact names the wire method.
    fn invoke_vcs(shared: &Arc<Self>, id: Value, method: &str, params: Value, handler: VcsHandler) {
        if !params.is_object() {
            return shared.respond(
                &id,
                Err(rpc_error(
                    error_codes::INVALID_PARAMS,
                    "A VCS request needs object params.",
                )),
            );
        }
        let method = method.to_string();
        let key = request_key(&id);
        let cancellation = Cancellation::new();
        lock(&shared.state).incoming.insert(
            key.clone(),
            Running {
                function_id: method.clone(),
                cancellation: cancellation.clone(),
            },
        );
        let worker = Arc::clone(shared);
        let thread_key = key.clone();
        let thread_id = id.clone();
        let thread_method = method.clone();
        let spawned = thread::Builder::new()
            .name(format!(
                "lithe-vcs-{}",
                method.trim_start_matches(methods::VCS_PREFIX)
            ))
            .spawn(move || {
                let method = thread_method;
                let ended = Cancellation::new();
                let diagnostic_operation_id =
                    crate::diagnostics::request_operation_id(&Value::Null, &thread_id);
                let context = VcsContext::new(Context {
                    shared: Arc::clone(&worker),
                    function_id: method.clone(),
                    operation_id: Value::Null,
                    diagnostic_operation_id,
                    host: Host::new(
                        Arc::clone(&worker),
                        vec![cancellation.clone(), ended.clone()],
                    ),
                    cancellation,
                    workspace_context: None,
                    caller: None,
                    reporting: AtomicBool::new(true),
                    quiet_success: AtomicBool::new(false),
                });
                let started = Instant::now();
                let outcome =
                    catch_unwind(AssertUnwindSafe(|| handler(params, &context))).map(|answer| {
                        answer.and_then(|value| {
                            vcs::result(value)
                                .ok_or_else(|| FunctionError::internal("invalid_vcs_result"))
                        })
                    });
                context.context.reporting.store(false, Ordering::SeqCst);
                ended.cancel();
                let answer = worker.function_answer(
                    &context.context,
                    &method,
                    outcome,
                    started,
                    MAX_VCS_RESULT_BYTES,
                );
                lock(&worker.state).incoming.remove(&thread_key);
                worker.respond(&thread_id, answer);
            });
        if spawned.is_err() {
            lock(&shared.state).incoming.remove(&key);
            shared.failed(&method, "worker_start_failed");
            shared.respond(&id, Err(internal_response()));
        }
    }

    /// One `lithe/build/*` request, on a thread of its own, answered like a
    /// function call: its terminal fact names the wire method.
    fn invoke_build(
        shared: &Arc<Self>,
        id: Value,
        method: &str,
        params: Value,
        handler: BuildHandler,
    ) {
        let progressing = build::reports_progress(method);
        if !params.is_object() || (progressing && !params["operationID"].is_string()) {
            return shared.respond(
                &id,
                Err(rpc_error(
                    error_codes::INVALID_PARAMS,
                    "A build request needs object params and its wire operationID.",
                )),
            );
        }
        let method = method.to_string();
        let key = request_key(&id);
        let cancellation = Cancellation::new();
        lock(&shared.state).incoming.insert(
            key.clone(),
            Running {
                function_id: method.clone(),
                cancellation: cancellation.clone(),
            },
        );
        let operation_id = if progressing {
            params["operationID"].clone()
        } else {
            Value::Null
        };
        let worker = Arc::clone(shared);
        let thread_key = key.clone();
        let thread_id = id.clone();
        let thread_method = method.clone();
        let spawned = thread::Builder::new()
            .name(format!(
                "lithe-build-{}",
                method.trim_start_matches("lithe/build/")
            ))
            .spawn(move || {
                let method = thread_method;
                let ended = Cancellation::new();
                let diagnostic_operation_id =
                    crate::diagnostics::request_operation_id(&operation_id, &thread_id);
                let context = BuildContext::new(
                    Context {
                        shared: Arc::clone(&worker),
                        function_id: method.clone(),
                        operation_id,
                        diagnostic_operation_id,
                        host: Host::new(
                            Arc::clone(&worker),
                            vec![cancellation.clone(), ended.clone()],
                        ),
                        cancellation,
                        workspace_context: None,
                        caller: None,
                        reporting: AtomicBool::new(true),
                        quiet_success: AtomicBool::new(false),
                    },
                    &method,
                );
                let started = Instant::now();
                let outcome =
                    catch_unwind(AssertUnwindSafe(|| handler(params, &context))).map(|answer| {
                        answer.and_then(|value| {
                            build::result(&method, value)
                                .ok_or_else(|| FunctionError::internal("invalid_build_result"))
                        })
                    });
                context.context.reporting.store(false, Ordering::SeqCst);
                ended.cancel();
                let answer = worker.function_answer(
                    &context.context,
                    &method,
                    outcome,
                    started,
                    MAX_BUILD_RESULT_BYTES,
                );
                lock(&worker.state).incoming.remove(&thread_key);
                worker.respond(&thread_id, answer);
            });
        if spawned.is_err() {
            lock(&shared.state).incoming.remove(&key);
            shared.failed(&method, "worker_start_failed");
            shared.respond(&id, Err(internal_response()));
        }
    }

    /// The answer to one call. A cancelled call answers as cancelled whatever
    /// the handler returned, and only failures the host never sees in full
    /// are logged with a fixed category, without their private contents.
    fn function_answer(
        &self,
        context: &Context,
        function: &str,
        outcome: Result<Result<Value, FunctionError>, Box<dyn Any + Send>>,
        started: Instant,
        limit: usize,
    ) -> Answer {
        let cancelled = context.cancellation.is_cancelled();
        match outcome {
            _ if cancelled => Err(cancelled_response()),
            Ok(Ok(value)) => {
                let size = serde_json::to_vec(&value).map_or(usize::MAX, |bytes| bytes.len());
                if size > limit {
                    context.diagnostics().terminal(
                        function,
                        Some(&FunctionError::internal("result_limit")),
                        started,
                    );
                    Err(internal_response())
                } else {
                    let quiet = context.quiet_success.load(Ordering::SeqCst)
                        || lock(&self.state).quiet_success.contains(function);
                    if !quiet {
                        context.diagnostics().terminal(function, None, started);
                    }
                    Ok(value)
                }
            }
            Ok(Err(error)) => {
                if !matches!(error, FunctionError::Cancelled) {
                    context
                        .diagnostics()
                        .terminal(function, Some(&error), started);
                }
                Err(response_error(&error))
            }
            Err(_) => {
                let _ = context.diagnostics().record(
                    "operationFailed",
                    function,
                    Some("panic"),
                    None,
                    Some(started.elapsed().as_millis().min(9_007_199_254_740_991) as u64),
                );
                Err(internal_response())
            }
        }
    }

    /// A `lithe/function/*` request; it takes no host-request slot.
    fn request(self: &Arc<Self>, method: &str, params: Value) -> Outcome {
        self.exchange(method, params, false, &[], None)
    }
}

fn check_new_function(id: &str, functions: &BTreeMap<String, Handler>) -> Result<(), SdkError> {
    if !is_function_id(id) {
        return Err(SdkError::new(
            "sdk.function.invalidID",
            format!("Function ID {id:?} must be dot-separated lowerCamelCase segments of at most 128 bytes."),
        ));
    }
    if functions.contains_key(id) {
        return Err(SdkError::new(
            "sdk.function.duplicate",
            format!("Function {id} is already declared."),
        ));
    }
    if functions.len() >= MAX_FUNCTIONS {
        return Err(SdkError::new(
            "sdk.function.limit",
            format!("A backend serves at most {MAX_FUNCTIONS} functions."),
        ));
    }
    Ok(())
}

// Failure values can contain user data. Never format their messages or panic payloads
// into diagnostics; preserve the existing response contract separately.
pub(crate) fn failure_kind(error: &FunctionError) -> &'static str {
    match error {
        FunctionError::Plugin(_) => "plugin_error",
        FunctionError::Internal(_) => "internal_error",
        FunctionError::Cancelled => "cancelled",
    }
}

/// What a hook sees of `initialize`, before the backend answers it.
pub struct Initialize {
    params: Value,
    locale: Option<String>,
    functions_version: Option<u64>,
    build_version: Option<u64>,
    existing: Vec<String>,
    added: BTreeMap<String, Handler>,
}

impl Initialize {
    /// The host's `initialize` params.
    pub fn params(&self) -> &Value {
        &self.params
    }

    /// The host UI language as a BCP 47 tag from `initialize.locale`, or
    /// `None` when omitted, empty, or not a string.
    pub fn locale(&self) -> Option<&str> {
        self.locale.as_deref()
    }

    /// The plugin-function protocol version the backend will answer (0), or
    /// `None` when the host did not offer it.
    pub fn functions_version(&self) -> Option<u64> {
        self.functions_version
    }

    /// The `litheBuild` version the backend will answer, or `None` when it
    /// has no build handlers or the host offered no version it speaks.
    pub fn build_version(&self) -> Option<u64> {
        self.build_version
    }

    /// The `rootUri` as a path. For a plugin backend this is the plugin's
    /// `${stateDir}`, also the working directory.
    pub fn root_path(&self) -> Option<PathBuf> {
        self.params["rootUri"].as_str().and_then(file_uri_path)
    }

    /// Adds a function to the initial list, for example one that depends on
    /// state found at startup.
    pub fn function<F>(&mut self, id: &str, handler: F) -> Result<(), SdkError>
    where
        F: Fn(Value, &Context) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        if self.existing.iter().any(|existing| existing == id) {
            return Err(SdkError::new(
                "sdk.function.duplicate",
                format!("Function {id} is already declared."),
            ));
        }
        if self.existing.len() + self.added.len() >= MAX_FUNCTIONS {
            return Err(SdkError::new(
                "sdk.function.limit",
                format!("A backend serves at most {MAX_FUNCTIONS} functions."),
            ));
        }
        check_new_function(id, &self.added)?;
        self.added.insert(id.to_string(), Arc::new(handler));
        Ok(())
    }
}

/// The path of a `file:` URI, percent-decoded.
fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let mut path = String::from_utf8(decoded).ok()?;
    // `/C:/Users` on Windows.
    if cfg!(windows) && path.as_bytes().get(2) == Some(&b':') {
        path.remove(0);
    }
    while path.len() > 1 && path.ends_with('/') {
        path.pop();
    }
    Some(PathBuf::from(path))
}

/// One running function call.
pub struct Context {
    pub(crate) shared: Arc<Shared>,
    function_id: String,
    pub(crate) operation_id: Value,
    diagnostic_operation_id: Option<String>,
    cancellation: Cancellation,
    host: Host,
    workspace_context: Option<WorkspaceContext>,
    caller: Option<Caller>,
    pub(crate) reporting: AtomicBool,
    quiet_success: AtomicBool,
}

/// The plugin that called a function through Core's relay.
/// Core writes it from the identity of the calling session and a caller
/// cannot supply it, so a provider may key per-caller state by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    plugin_id: String,
}

impl Caller {
    /// The `caller` field of a relayed `lithe/function/invoke`, which is
    /// exactly `{ pluginID }` with a non-empty string.
    fn from_value(value: &Value) -> Option<Self> {
        let fields = value.as_object().filter(|fields| fields.len() == 1)?;
        let plugin_id = fields
            .get("pluginID")?
            .as_str()
            .filter(|plugin_id| !plugin_id.is_empty())?;
        Some(Self {
            plugin_id: plugin_id.to_string(),
        })
    }

    /// The calling plugin's ID, such as `dev.lithe.fixture.python`.
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }
}

impl Context {
    /// Omits only this call's successful terminal fact; failures remain visible.
    pub fn suppress_success_diagnostics(&self) {
        self.quiet_success.store(true, Ordering::SeqCst);
    }

    /// Structured diagnostics correlated with the host's original operation ID.
    pub fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            shared: Arc::clone(&self.shared),
            operation_id: self.diagnostic_operation_id.clone(),
        }
    }

    pub fn function_id(&self) -> &str {
        &self.function_id
    }

    /// Fires when the host cancels the call, withdraws its function, or
    /// shuts the backend down. Core has already ended the call by then, so a
    /// handler should stop its work and return promptly.
    pub fn cancellation(&self) -> &Cancellation {
        &self.cancellation
    }

    /// `Err(Cancelled)` once the call is cancelled, for use with `?`.
    pub fn check_cancelled(&self) -> Result<(), Cancelled> {
        self.cancellation.check()
    }

    /// Reports progress of this call; the host shows the latest report.
    /// `message` is cut to 1024 bytes and `percentage` to 100. Reports after
    /// the call ended are dropped.
    pub fn progress(&self, message: &str, percentage: Option<u8>) {
        if !self.reporting.load(Ordering::SeqCst) {
            return;
        }
        let mut report = json!({
            "operationID": self.operation_id,
            "message": bounded_text(message, MAX_MESSAGE_BYTES),
        });
        if let Some(percentage) = percentage {
            report["percentage"] = json!(percentage.min(100));
        }
        self.shared.write(
            &json!({ "jsonrpc": "2.0", "method": methods::FUNCTION_PROGRESS, "params": report }),
        );
    }

    /// Host services for this call. A request still waiting for the host
    /// when the call is cancelled or ends fails with `sdk.call.cancelled`,
    /// which `?` turns into a cancelled answer; the SDK also cancels it on
    /// the wire.
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The `{ contextID, generation }` of the window the call came from;
    /// `None` for calls from no workspace, such as a view or page shown
    /// without one.
    pub fn workspace_context(&self) -> Option<&WorkspaceContext> {
        self.workspace_context.as_ref()
    }

    /// The plugin that called this function through Core's relay. `None`
    /// when the host started the call, and for a `caller` of any other
    /// shape.
    pub fn caller(&self) -> Option<&Caller> {
        self.caller.as_ref()
    }

    /// `host().credentials()`.
    pub fn credentials(&self) -> Credentials {
        self.host.credentials()
    }

    pub fn backend(&self) -> BackendHandle {
        BackendHandle {
            shared: Arc::clone(&self.shared),
        }
    }
}

/// A single host-authorized source snapshot for a shortcut import.
pub struct KeymapImportRequest {
    provider_id: String,
    snapshot_id: String,
}

/// A source file in the host's selected, read-only snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapSourceFile {
    pub id: String,
    pub path: String,
    pub byte_count: u64,
}

impl KeymapImportRequest {
    pub fn provider_id(&self) -> &str {
        &self.provider_id
    }
    pub fn snapshot_id(&self) -> &str {
        &self.snapshot_id
    }

    /// Lists the declared files captured for this request. The path is
    /// relative to the selected source and is only a label, never authority.
    pub fn list_inputs(&self, host: &Host) -> Result<Vec<KeymapSourceFile>, SdkError> {
        let result = host.request(
            "lithe/host/keymapImport/listInputs",
            json!({
                "providerID": self.provider_id, "snapshotID": self.snapshot_id
            }),
        )?;
        let invalid = || {
            SdkError::new(
                "sdk.keymap.invalidResponse",
                "Invalid shortcut source list.",
            )
        };
        let files = result
            .get("files")
            .and_then(Value::as_array)
            .filter(|files| files.len() <= 128)
            .ok_or_else(invalid)?;
        files
            .iter()
            .map(|file| {
                let id = file
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| valid_snapshot_id(id))
                    .ok_or_else(invalid)?;
                let path = file
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|path| !path.is_empty() && path.len() <= 4096)
                    .ok_or_else(invalid)?;
                let byte_count = file
                    .get("byteCount")
                    .and_then(Value::as_u64)
                    .filter(|size| *size <= 1_048_576)
                    .ok_or_else(invalid)?;
                Ok(KeymapSourceFile {
                    id: id.into(),
                    path: path.into(),
                    byte_count,
                })
            })
            .collect()
    }

    /// Reads one bounded chunk from a file ID returned by `list_inputs`.
    pub fn read_chunk(
        &self,
        host: &Host,
        file_id: &str,
        offset: u64,
        maximum_bytes: u32,
    ) -> Result<Vec<u8>, SdkError> {
        let invalid = || SdkError::new("sdk.keymap.invalidChunk", "Invalid shortcut source chunk.");
        if !valid_snapshot_id(file_id)
            || offset > 1_048_576
            || maximum_bytes == 0
            || maximum_bytes > 131_072
        {
            return Err(invalid());
        }
        let result = host.request(
            "lithe/host/keymapImport/readChunk",
            json!({
                "providerID": self.provider_id, "snapshotID": self.snapshot_id,
                "fileID": file_id, "offset": offset, "maximumBytes": maximum_bytes
            }),
        )?;
        let encoded = result
            .get("data")
            .and_then(Value::as_str)
            .filter(|data| data.len() <= 174_764)
            .ok_or_else(invalid)?;
        let bytes = BASE64.decode(encoded).map_err(|_| invalid())?;
        if bytes.len() > maximum_bytes as usize {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

fn valid_keymap_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_snapshot_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// A clonable handle to a backend for any thread.
#[derive(Clone)]
pub struct BackendHandle {
    shared: Arc<Shared>,
}

impl BackendHandle {
    /// Structured facts outside a call; no operation ID is fabricated.
    pub fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            shared: Arc::clone(&self.shared),
            operation_id: None,
        }
    }

    /// The negotiated plugin-function protocol version (0); `None` before
    /// `initialize` or when the host did not offer it.
    pub fn functions_version(&self) -> Option<u64> {
        self.shared.functions_version()
    }

    /// The negotiated `litheBuild` version; `None` before `initialize`, when
    /// the backend has no build handlers, or when the host offered no
    /// version it speaks.
    pub fn build_version(&self) -> Option<u64> {
        lock(&self.shared.state).build_version
    }

    /// The host UI language from the completed `initialize` request, or `None`
    /// before `initialize` completes, when omitted, or after the session ends.
    pub fn locale(&self) -> Option<String> {
        lock(&self.shared.state).locale.clone()
    }

    /// IDs of the functions the backend currently serves, sorted.
    pub fn function_ids(&self) -> Vec<String> {
        lock(&self.shared.state).functions.keys().cloned().collect()
    }

    /// Adds a function after `initialize` and waits until the host accepted
    /// it. The handler is installed first, because the host may invoke it as
    /// soon as its registry changed.
    pub fn register_function<F>(&self, id: &str, handler: F) -> Result<(), SdkError>
    where
        F: Fn(Value, &Context) -> Result<Value, FunctionError> + Send + Sync + 'static,
    {
        let _order = lock(&self.shared.registrations);
        {
            let mut state = lock(&self.shared.state);
            state.require_functions()?;
            check_new_function(id, &state.functions)?;
            state.functions.insert(id.to_string(), Arc::new(handler));
        }
        let registered = self.shared.request(
            methods::FUNCTION_REGISTER,
            json!({ "functions": [{ "id": id }] }),
        );
        if registered.is_err() {
            lock(&self.shared.state).functions.remove(id);
        }
        registered.map(drop)
    }

    /// Withdraws a function and waits until the host accepted it. The host
    /// ends the function's running calls as revoked, and the SDK cancels
    /// them. A handler must not withdraw its own function: that revokes the
    /// call it runs in.
    pub fn unregister_function(&self, id: &str) -> Result<(), SdkError> {
        let _order = lock(&self.shared.registrations);
        {
            let state = lock(&self.shared.state);
            state.require_functions()?;
            if !state.functions.contains_key(id) {
                return Err(SdkError::new(
                    "sdk.function.unknown",
                    format!("Function {id} is not registered."),
                ));
            }
        }
        self.shared
            .request(methods::FUNCTION_UNREGISTER, json!({ "ids": [id] }))?;
        let running: Vec<_> = {
            let mut state = lock(&self.shared.state);
            state.functions.remove(id);
            state.quiet_success.remove(id);
            state
                .incoming
                .values()
                .filter(|running| running.function_id == id)
                .map(|running| running.cancellation.clone())
                .collect()
        };
        running.iter().for_each(Cancellation::cancel);
        Ok(())
    }

    /// Host services, for work outside a function call; usable once the
    /// session is ready.
    pub fn host(&self) -> Host {
        Host::new(Arc::clone(&self.shared), Vec::new())
    }

    /// `host().credentials()`.
    pub fn credentials(&self) -> Credentials {
        self.host().credentials()
    }
}

/// The cancellation of one call, or of work a plugin may stop for its own
/// reasons (see [`Host::with_cancellation`]). Clones observe the same token.
#[derive(Clone)]
pub struct Cancellation(Arc<CancellationInner>);

struct CancellationInner {
    state: Mutex<CancellationState>,
    changed: Condvar,
}

struct CancellationState {
    cancelled: bool,
    next_watch: u64,
    callbacks: Vec<(u64, Box<dyn FnOnce() + Send>)>,
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new()
    }
}

impl Cancellation {
    pub fn new() -> Self {
        Self(Arc::new(CancellationInner {
            state: Mutex::new(CancellationState {
                cancelled: false,
                next_watch: 0,
                callbacks: Vec::new(),
            }),
            changed: Condvar::new(),
        }))
    }

    pub fn is_cancelled(&self) -> bool {
        lock(&self.0.state).cancelled
    }

    /// `Err(Cancelled)` once cancelled, for use with `?`.
    pub fn check(&self) -> Result<(), Cancelled> {
        if self.is_cancelled() {
            Err(Cancelled)
        } else {
            Ok(())
        }
    }

    /// Blocks for at most `timeout`, and returns whether the call was
    /// cancelled. Use it instead of `thread::sleep` between retries.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let state = lock(&self.0.state);
        let (state, _) = self
            .0
            .changed
            .wait_timeout_while(state, timeout, |state| !state.cancelled)
            .unwrap_or_else(PoisonError::into_inner);
        state.cancelled
    }

    /// Runs `callback` once, when the call is cancelled, or right away when
    /// it already is: for example to cancel a query a driver is running.
    /// The callback runs on the thread that cancels, so it must not block.
    pub fn on_cancel(&self, callback: impl FnOnce() + Send + 'static) {
        let _ = self.watch(callback);
    }

    /// Cancels: wakes waiters and runs the callbacks, once.
    pub fn cancel(&self) {
        let callbacks = {
            let mut state = lock(&self.0.state);
            if state.cancelled {
                return;
            }
            state.cancelled = true;
            std::mem::take(&mut state.callbacks)
        };
        self.0.changed.notify_all();
        for (_, callback) in callbacks {
            callback();
        }
    }

    /// Like [`on_cancel`](Self::on_cancel), but removable with
    /// [`unwatch`](Self::unwatch); `None` when already cancelled, after
    /// running `callback`.
    pub(crate) fn watch(&self, callback: impl FnOnce() + Send + 'static) -> Option<u64> {
        let mut state = lock(&self.0.state);
        if state.cancelled {
            drop(state);
            callback();
            return None;
        }
        let watch = state.next_watch;
        state.next_watch += 1;
        state.callbacks.push((watch, Box::new(callback)));
        Some(watch)
    }

    pub(crate) fn unwatch(&self, watch: u64) {
        lock(&self.0.state)
            .callbacks
            .retain(|(other, _)| *other != watch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn file_uris_become_paths() {
        assert_eq!(
            file_uri_path("file:///var/state/"),
            Some(PathBuf::from("/var/state"))
        );
        assert_eq!(
            file_uri_path("file://localhost/a%20b/%C3%A9"),
            Some(PathBuf::from("/a b/é"))
        );
        assert_eq!(file_uri_path("file:///"), Some(PathBuf::from("/")));
        assert_eq!(file_uri_path("https://example.com/"), None);
        assert_eq!(file_uri_path("file:///bad%zz"), None);
    }

    #[test]
    fn cancellation_wakes_waiters_and_runs_callbacks_once() {
        let cancellation = Cancellation::new();
        assert!(!cancellation.wait_timeout(Duration::ZERO));
        let (sender, receiver) = mpsc::channel();
        let early = sender.clone();
        cancellation.on_cancel(move || early.send("registered").unwrap());
        let waiter = {
            let cancellation = cancellation.clone();
            thread::spawn(move || cancellation.wait_timeout(Duration::from_secs(10)))
        };
        cancellation.cancel();
        cancellation.cancel();
        assert!(waiter.join().unwrap());
        cancellation.on_cancel(move || sender.send("late").unwrap());
        let received: Vec<_> = receiver.try_iter().collect();
        assert_eq!(received, ["registered", "late"]);
        assert_eq!(cancellation.check(), Err(Cancelled));
    }
}
