//! Plugin functions: plugin-private actions a backend registers and the host
//! invokes on behalf of the same plugin, next to the typed domain protocols.
//!
//! The protocol version is the `backend` capability version, negotiated in
//! `initialize` under `capabilities.experimental.litheFunctions`,
//! independently of `litheBuild`, so a backend can speak either one. The
//! protocol covers function registration and invocation, the host services of
//! `host_request` (credentials, `lithe/host/getCapabilities`, subscriptions,
//! workspace contexts with a workspace context on invocations, typed host
//! failure codes and details, host notifications), and the cross-plugin
//! function relay (`lithe/host/functions/*`) with the Core-written `caller`
//! of an invocation, and the channels between two plugins
//! (`lithe/host/channels/*`). Functions never replace a domain
//! operation: a build model, dependency tree, or task still travels over its
//! typed `lithe/build/*` method and Core's plan and decode commands. This
//! crate holds the deterministic rules (identifiers, registration, invocation
//! planning, outcome and progress normalization, and the refusal of requests a
//! backend may not make); the session engine applies them to live traffic.
//! The rules live in the plugin contract
//! (`shared/plugins/contract/v1/README.md`, "Plugin functions"). The
//! [`host_api`] commands expose the same host-method catalog to native
//! dispatchers.

pub mod host_api;
pub mod workflow;

use lithe_plugin_language_servers::is_protocol_name;
use lithe_plugin_model::capabilities::{
    offered_versions, versions as capability_versions, BACKEND,
};
use lithe_plugin_model::{is_content_scheme, is_function_id, is_tool_id, MAX_FUNCTION_ID_BYTES};
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;

mod channels;
mod failures;
mod functions;
mod host_notifications;
mod host_params;
mod host_requests;
mod tools;
mod workspace_services;

pub use channels::*;
pub use failures::*;
pub use functions::*;
pub use host_notifications::*;
pub use host_params::*;
pub use host_requests::*;
pub use tools::*;

/// Key under `capabilities.experimental` on both sides of the exchange.
const EXPERIMENTAL_KEY: &str = "litheFunctions";

/// Plugin-function protocol versions this client speaks: the versions of the
/// `backend` capability.
fn supported_versions() -> Vec<u64> {
    offered_versions(capability_versions(BACKEND))
}

/// Feature name recorded in the session's server capabilities once a backend
/// answered a supported version with a valid function list.
pub const FUNCTIONS_FEATURE: &str = "litheFunctions";

/// Host-to-backend request that runs one registered function.
pub const INVOKE_METHOD: &str = "lithe/function/invoke";

/// Backend-to-host request adding functions after `initialize`.
pub const REGISTER_METHOD: &str = "lithe/function/register";

/// Backend-to-host request withdrawing functions; running calls are revoked.
pub const UNREGISTER_METHOD: &str = "lithe/function/unregister";

/// Backend-to-host notification reporting progress of one running call.
pub const PROGRESS_METHOD: &str = "lithe/function/progress";

/// Upper bound of functions one session may have registered at a time.
const MAX_FUNCTIONS: usize = 256;

const MAX_PLUGIN_ID_BYTES: usize = 128;

const MAX_PLUGIN_ERROR_CODE_BYTES: usize = 64;

/// Bound of a backend-supplied failure or progress message, in UTF-8 bytes.
const MAX_MESSAGE_BYTES: usize = 1024;

/// Bound of one serialized function result. Larger documents belong in a
/// domain protocol with its own decoder, not in a plugin-private reply.
pub const MAX_RESULT_BYTES: usize = 1 << 20;

/// Bound of the lines one `lithe/host/agents/write` carries, in UTF-8 bytes
/// together. A prompt with images is one line of base64 to the agent CLI, so
/// the write has a bound of its own instead of `hostRequestBytes`.
pub const MAX_AGENT_WRITE_BYTES: usize = 16 << 20;

/// Bound of one serialized `lithe/host/agents/write` request: the lines of
/// [`MAX_AGENT_WRITE_BYTES`] with room for their JSON escapes, which can
/// double a line of JSON. The agent runtime then checks the lines themselves.
pub const MAX_AGENT_WRITE_REQUEST_BYTES: usize = 2 * MAX_AGENT_WRITE_BYTES;

/// Upper bound of one invocation's deadline, matching build-provider requests.
pub const MAX_FUNCTION_TIMEOUT_MS: u64 = 60 * 60_000;

/// Host service that keeps secrets for the plugin, private to its ID.
pub const HOST_SERVICE_CREDENTIALS: &str = "credentials";

/// Host service listing open workspace contexts and their folders, granted
/// by `workspace.metadata` to a `backend` process.
pub const HOST_SERVICE_WORKSPACE: &str = "workspace";

/// Capability discovery. Every negotiated plugin-owned session has it;
/// Core answers it without involving the host.
const HOST_SERVICE_HOST: &str = "host";

/// Ending subscriptions other services created. Every negotiated
/// plugin-owned session has it, because only the session that holds a
/// subscription can name it.
const HOST_SERVICE_SUBSCRIPTIONS: &str = "subscriptions";

/// Calls into the functions other plugins export. The grant comes from the
/// manifest's `requires.pluginFunctions.calls`, not from a permission: the
/// caller's declaration plus the provider's `exports` is the consent, and
/// Core's relay checks both on every call.
pub const HOST_SERVICE_FUNCTIONS: &str = "functions";

/// Services granted as a whole by their aggregate grant. Every other host
/// method is granted individually, so adding a method to `workspace` or
/// `editor` never widens an existing permission.
pub(crate) const GRANTABLE_HOST_SERVICES: &[&str] = &[
    HOST_SERVICE_CREDENTIALS,
    HOST_SERVICE_WORKSPACE,
    HOST_SERVICE_FUNCTIONS,
    HOST_SERVICE_CHANNELS,
    HOST_SERVICE_TOOLS,
];

/// Whether a launch grant names a service granted as a whole or an implemented
/// host method.
pub fn is_host_grant(grant: &str) -> bool {
    GRANTABLE_HOST_SERVICES.contains(&grant)
        || HOST_METHODS
            .iter()
            .any(|entry| entry.method == grant && entry.permission.is_some())
}

/// Methods admitted by one manifest permission. The platform intersects these
/// with its registered method handlers before starting the backend.
pub fn methods_for_permission(permission: &str) -> Vec<&'static str> {
    HOST_METHODS
        .iter()
        .filter(|entry| entry.permission == Some(permission))
        .map(|entry| entry.method)
        .collect()
}

/// Permissions for the additive host services.
pub const HOST_PERMISSIONS: &[&str] = &[
    "window.input",
    PERMISSION_WINDOW_SHOW,
    "window.openSettings",
    "workspace.requestTrust",
    "workspace.openFolder",
    "settings.watch",
    "views.refresh",
    "output.write",
    "window.progress",
    "statusBar.write",
    "clipboard.read",
    "clipboard.write",
    "workspace.reveal",
    "workspace.directoryMarks",
    "workspace.recentProjects.read",
    "workspace.recentProjects.write",
    "network.request",
    "workspace.files.read",
    "workspace.files.watch",
    "build.execute",
    "build.model.read",
    "build.options.write",
    "diagnostics.check",
    "diagnostics.read",
    "operations.read",
    "operations.stop",
    "run.configurations.execute",
    "run.configurations.read",
    "symbols.read",
    "build.options.read",
    "build.configuration.watch",
    "workspace.search",
    PERMISSION_WORKSPACE_SEARCH_PROVIDERS,
    "documents.read",
    "editor.edit",
    "editor.actions",
    "editor.providers",
    "themes.register",
    "editor.open",
    "preview.open",
    "browser.open",
    "window.messages",
    "terminal.create",
    "keymaps.readSelectedSources",
    "tests.start",
    "run.start",
    "debug.start",
    PERMISSION_LANGUAGE_SERVER_REQUEST,
    PERMISSION_DOCUMENTS_CONTENT_PROVIDER,
    PERMISSION_DOCUMENTS_SAVE,
    PERMISSION_WORKSPACE_FILES_WRITE,
    PERMISSION_AGENTS_NATIVE,
    PERMISSION_AGENTS_USAGE,
    PERMISSION_AI_GENERATE,
    PERMISSION_GIT_STAGED_READ,
    PERMISSION_GIT_REPOSITORIES_READ,
];

/// Permission of `lithe/host/git/stagedChanges` (plan API-42): the backend
/// reads what the next commit contains. Files that may hold credentials are
/// listed without their contents, and nothing else of the repository is read.
pub const PERMISSION_GIT_STAGED_READ: &str = "git.staged.read";

/// Reads the staged changes the commit panel would commit (plan API-42).
pub const GIT_STAGED_CHANGES: &str = "lithe/host/git/stagedChanges";

/// Permission of `lithe/host/git/repositories` (plan API-42): the backend reads
/// where the workspace's repository and its worktrees are and which branch each
/// has checked out. Commits, changes and file contents are not part of it.
pub const PERMISSION_GIT_REPOSITORIES_READ: &str = "git.repositories.read";

/// Reads the repositories of a workspace with their worktrees (plan API-42).
pub const GIT_REPOSITORIES: &str = "lithe/host/git/repositories";

/// Permission of `lithe/host/ai/generate` (plan API-34): the backend asks the
/// host to generate text once with the AI provider the user configured, the
/// same provider setup the host uses for commit messages and pull request
/// descriptions. It grants nothing else and reads no other AI data.
pub const PERMISSION_AI_GENERATE: &str = "ai.generate";

/// Permission to show the plugin's own windows and mark its own views
/// with a badge (plan API-13), never another plugin's or the host's.
pub const PERMISSION_WINDOW_SHOW: &str = "window.show";

/// Asks the host to confirm trust; a plugin never supplies the decision.
pub const WORKSPACE_REQUEST_TRUST: &str = "lithe/host/workspace/requestTrust";
/// Requests a user-confirmed folder open or the native picker.
pub const WORKSPACE_OPEN_FOLDER: &str = "lithe/host/workspace/openFolder";
/// Navigates to a host-owned settings destination.
pub const WINDOW_OPEN_SETTINGS: &str = "lithe/host/window/openSettings";
/// Updates a dot on the caller’s own tool window or editor tab.
pub const WINDOW_SET_VIEW_BADGE: &str = "lithe/host/window/setViewBadge";
/// Shows the workspace changes without returning their contents.
pub const EDITOR_SHOW_WORKSPACE_CHANGES: &str = "lithe/host/editor/showWorkspaceChanges";
/// Starts or resynchronizes live settings for one context.
pub const SETTINGS_WATCH: &str = "lithe/host/settings/watch";

/// Opens or raises one of the plugin's own tool windows or application
/// windows (plan API-13).
pub const WINDOW_SHOW_VIEW: &str = "lithe/host/window/showView";

/// Broadcasts a bounded topic notification to this plugin's open native views
/// (plan API-13), optionally scoped to one workspace context.
pub const VIEWS_NOTIFY: &str = "lithe/host/views/notify";

/// Opens one of the plugin's own tool window views in an editor tab of the
/// host (plan API-28).
pub const EDITOR_OPEN_VIEW: &str = "lithe/host/editor/openView";

/// Generates text once with the AI provider the user configured (plan
/// API-34).
pub const AI_GENERATE: &str = "lithe/host/ai/generate";

/// Host service of agent sessions (plan API-45). Core answers its methods
/// itself; the host never sees them.
pub const HOST_SERVICE_AGENTS: &str = "agents";

/// Permission of `lithe/host/agents/write` and `lithe/host/agents/report`
/// (plan API-45): the backend translates the native sessions of its own
/// agents and receives their `lithe/host/agents/did*` notifications.
pub const PERMISSION_AGENTS_NATIVE: &str = "agents.native";

/// Permission of `lithe/host/agents/usage` (plan API-45): usage and quota
/// totals of the agents the user consented to, numbers and model names only.
pub const PERMISSION_AGENTS_USAGE: &str = "agents.usage.read";

/// Permission of the `languageServer` host service (plan API-25): a backend
/// may send requests and notifications to, and report the status of, the
/// language servers its own plugin declares.
pub const PERMISSION_LANGUAGE_SERVER_REQUEST: &str = "languageServer.request";

/// Permission of `workspace/registerSearchProvider` (plan API-08): the
/// backend registers custom Search Everywhere providers for a workspace
/// context.
pub(crate) const PERMISSION_WORKSPACE_SEARCH_PROVIDERS: &str = "workspace.searchProviders";

/// Registers a backend function as a custom Search Everywhere provider for a
/// workspace context (plan API-08).
pub const WORKSPACE_REGISTER_SEARCH_PROVIDER: &str = "lithe/host/workspace/registerSearchProvider";

/// Host icon IDs admitted for a search provider's tab and rows.
pub const SEARCH_PROVIDER_ICON_IDS: &[&str] = &[
    "search",
    "plugin",
    "database",
    "services",
    "terminal",
    "run",
    "debug",
    "settings",
    "git",
    "problems",
    "tool-window",
];

/// Maximum UTF-8 byte length of a search provider's localized display title.
pub const MAX_SEARCH_PROVIDER_TITLE_BYTES: usize = 64;

/// Permission of `documents/registerContentProvider` (plan API-12): the
/// backend supplies the read-only text of URIs of a scheme it registers.
pub(crate) const PERMISSION_DOCUMENTS_CONTENT_PROVIDER: &str = "documents.contentProvider";

/// Permission of `documents/save`, `saveAs` and `close` (plan API-11): the
/// backend asks the document's owner to write or close an open document. A
/// close saves first; the owner never discards the user's edits for it.
pub(crate) const PERMISSION_DOCUMENTS_SAVE: &str = "documents.save";

/// Permission of `workspace/create`, `rename`, `copy` and `trash` (plan
/// API-11): the backend changes files inside the context's root folders.
/// None of them overwrites a file, and `trash` moves to the system trash
/// instead of deleting.
pub(crate) const PERMISSION_WORKSPACE_FILES_WRITE: &str = "workspace.files.write";

const CREDENTIALS_GET: &str = "lithe/host/credentials/get";

const CREDENTIALS_SET: &str = "lithe/host/credentials/set";

const CREDENTIALS_DELETE: &str = "lithe/host/credentials/delete";

/// Host method that reports the protocol version and granted host services.
pub const GET_CAPABILITIES: &str = "lithe/host/getCapabilities";

const SUBSCRIPTIONS_DISPOSE: &str = "lithe/host/subscriptions/dispose";

const WORKSPACE_LIST_CONTEXTS: &str = "lithe/host/workspace/listContexts";

const WORKSPACE_GET_CONTEXT: &str = "lithe/host/workspace/getContext";

const WORKSPACE_GET_FOLDERS: &str = "lithe/host/workspace/getFolders";

/// Paths of a remote context's root folders on the remote host (plan
/// API-40). `workspace.metadata` admits it as a grant of its own, not as
/// part of the `workspace` service, so a host that does not serve it leaves
/// it out of the session and adding it widened no existing grant.
const WORKSPACE_GET_HOST_PATHS: &str = "lithe/host/workspace/getHostPaths";

/// Retains a workspace lease so the host keeps the backend process alive while
/// the workspace stays open, until disposed or the context or session ends
/// (plan API-05). `workspace.metadata` admits it as a grant of its own, not as
/// part of the `workspace` service, so a host that does not serve it leaves it
/// out of the session and adding it widens no existing grant.
pub const WORKSPACE_RETAIN: &str = "lithe/host/workspace/retain";

/// Reads the recent projects list and the retention capacity (plan API-05).
/// `workspace.recentProjects.read` admits it as a grant of its own, so a host
/// that does not serve it leaves it out of the session.
pub const WORKSPACE_RECENT_PROJECTS_LIST: &str = "lithe/host/workspace/recentProjects.list";

/// Applies a batch of edits to the recent projects list, optionally as a dry
/// run (plan API-05). `workspace.recentProjects.write` admits it.
pub const WORKSPACE_RECENT_PROJECTS_EDIT: &str = "lithe/host/workspace/recentProjects.edit";

/// Sets the unpinned retention capacity, optionally as a dry run (plan
/// API-05). `workspace.recentProjects.write` admits it.
pub const WORKSPACE_RECENT_PROJECTS_SET_CAPACITY: &str =
    "lithe/host/workspace/recentProjects.setCapacity";

/// Largest unpinned retention capacity a `setCapacity` request may name.
pub(crate) const MAX_RECENT_PROJECT_CAPACITY: usize = 200;

/// Most root IDs one `getHostPaths` request may name.
const MAX_HOST_PATH_ROOTS: usize = 256;

/// Backend request listing the plugins that export a function it may call.
pub const FUNCTIONS_PROVIDERS: &str = "lithe/host/functions/providers";

/// Backend request calling a function another plugin exports.
pub const FUNCTIONS_INVOKE: &str = "lithe/host/functions/invoke";

const MAX_CREDENTIAL_KEY_BYTES: usize = 128;

/// Bound of one stored secret, in UTF-8 bytes; enough for a password, a
/// token, or a private key, not for documents.
pub(crate) const MAX_CREDENTIAL_SECRET_BYTES: usize = 16 * 1024;

/// Host requests one session may have awaiting the host's answer.
pub const MAX_PENDING_HOST_REQUESTS: usize = 16;

/// Bound of the serialized `details` object of one host failure; enough
/// for a few numbers and identifiers, not for documents.
pub(crate) const MAX_HOST_DETAILS_BYTES: usize = 4 * 1024;

/// Bound of the serialized params of one host-to-backend notification,
/// the same as one function result.
pub const MAX_HOST_NOTIFICATION_BYTES: usize = MAX_RESULT_BYTES;

/// Stable codes of the plugin-function contract. Synchronous refusals carry
/// them in `CoreError::details`; asynchronous outcomes in the runtime error's
/// `code`; refused backend requests in the JSON-RPC error's `data.code`.
pub mod codes {
    /// The session cannot serve plugin functions: it belongs to no plugin, or
    /// its backend did not negotiate the protocol.
    pub const UNAVAILABLE: &str = "plugin.function.unavailable";
    /// The function is not registered on the session.
    pub const UNKNOWN: &str = "plugin.function.unknown";
    /// The reference names another plugin than the one owning the session.
    pub const WRONG_PLUGIN: &str = "plugin.function.wrongPlugin";
    /// The plugin or function ID of the reference is malformed.
    pub const INVALID_REFERENCE: &str = "plugin.function.invalidReference";
    /// Invocation params are not a JSON object.
    pub const INVALID_PARAMS: &str = "plugin.function.invalidParams";
    /// A register or unregister request was refused as a whole.
    pub const INVALID_REGISTRATION: &str = "plugin.function.invalidRegistration";
    /// The backend answered the invocation with an error.
    pub const FAILED: &str = "plugin.function.failed";
    /// The backend's answer has no result or exceeds the result bound.
    pub const INVALID_RESULT: &str = "plugin.function.invalidResult";
    /// The function was unregistered while the call was running.
    pub const REVOKED: &str = "plugin.function.revoked";
    /// The backend asked the host to dispatch a domain operation or function,
    /// which could route back to the backend itself.
    pub const RECURSIVE_CALL: &str = "plugin.function.recursiveCall";
    /// The backend asked for a host capability this host does not offer.
    pub const HOST_UNAVAILABLE: &str = "plugin.host.unavailable";
    /// The host offers the service, but the plugin's permissions do not
    /// grant it to this session.
    pub const HOST_PERMISSION_DENIED: &str = "plugin.host.permissionDenied";
    /// A host-service request has malformed or unknown params.
    pub const HOST_INVALID_PARAMS: &str = "plugin.host.invalidParams";
    /// The host could not perform the service.
    pub const HOST_FAILED: &str = "plugin.host.failed";
    /// The request names a workspace context that was closed or replaced
    /// by a newer generation.
    pub const HOST_CONTEXT_EXPIRED: &str = "plugin.host.contextExpired";
    /// The context's authority (for example a remote workspace) does not
    /// implement the requested file or process operation. The host never
    /// falls back to the local placeholder directory.
    pub const HOST_AUTHORITY_UNSUPPORTED: &str = "plugin.host.authorityUnsupported";
    /// A versioned write found a newer version than the one it names.
    pub const HOST_VERSION_CONFLICT: &str = "plugin.host.versionConflict";
    /// The request exceeds a host limit on size or count. Retrying the same
    /// request fails again; rate limits are `HOST_RATE_LIMITED`.
    pub const HOST_LIMIT_EXCEEDED: &str = "plugin.host.limitExceeded";
    /// The backend cancelled the request, or the host stopped it.
    pub const HOST_CANCELLED: &str = "plugin.host.cancelled";
    /// The host's own deadline for the operation passed.
    pub const HOST_TIMEOUT: &str = "plugin.host.timeout";
    /// The resource the request names (a file, a document, a window) does
    /// not exist or is no longer open.
    pub const HOST_NOT_FOUND: &str = "plugin.host.notFound";
    /// The resource exists but may not be changed.
    pub const HOST_READ_ONLY: &str = "plugin.host.readOnly";
    /// The params are well formed, but this host does not implement an
    /// option they ask for.
    pub const HOST_UNSUPPORTED_OPTION: &str = "plugin.host.unsupportedOption";
    /// The resource is not in the state the operation needs, for example a
    /// document with unsaved changes or of another kind; the backend changes
    /// the state or the request, not merely retries.
    pub const HOST_PRECONDITION_FAILED: &str = "plugin.host.preconditionFailed";
    /// The host cannot serve the request at the moment, for example while
    /// the user composes text or an index loads; the same request may
    /// succeed later.
    pub const HOST_BUSY: &str = "plugin.host.busy";
    /// The plugin made too many requests of this kind recently; the same
    /// request may succeed after a while.
    pub const HOST_RATE_LIMITED: &str = "plugin.host.rateLimited";
    /// A tool definition the request references resolves to no executable
    /// for this workspace; `details` carries `{tool, reason}`.
    pub const HOST_TOOL_UNRESOLVED: &str = "plugin.host.toolUnresolved";
    /// The language server a `languageServer` request names is not running
    /// in the context: it is starting, stopped, crashed, or not started.
    pub const HOST_LANGUAGE_SERVER_UNAVAILABLE: &str = "plugin.host.languageServerUnavailable";
    /// The language server answered a forwarded request with an error; the
    /// failure's `details` carry the server's `code` and `message`.
    pub const HOST_LANGUAGE_SERVER_ERROR: &str = "plugin.host.languageServerError";
    /// The method or command is not in the language server's declared
    /// `requestMethods`, `commands`, or allowed notifications.
    pub const HOST_METHOD_NOT_DECLARED: &str = "plugin.host.methodNotDeclared";
    /// The request names a contribution, such as a language server, that
    /// another plugin owns.
    pub const HOST_FOREIGN_CONTRIBUTION: &str = "plugin.host.foreignContribution";
    /// The connection to the remote workspace host was lost while the
    /// operation ran. Whether the operation took effect on the host is
    /// unknown; the backend asks again once the context is current.
    pub const HOST_REMOTE_DISCONNECTED: &str = "plugin.host.remoteDisconnected";
    /// The plugin has no package or managed runtime for the remote host's
    /// platform, so the process the request needs cannot run there.
    pub const HOST_PLATFORM_UNAVAILABLE: &str = "plugin.host.platformUnavailable";
    /// The file or folder the request would create, or the target of a
    /// rename, copy or save as, already exists. The host never overwrites
    /// it.
    pub const HOST_ALREADY_EXISTS: &str = "plugin.host.alreadyExists";
    /// The file on disk changed, or was deleted, after the document last
    /// read or wrote it, so a save would overwrite a change the document
    /// does not hold. Nothing was written; the user settles the conflict.
    pub const HOST_DISK_CHANGED: &str = "plugin.host.diskChanged";
    /// A page's call or a host operation ended because the backend process
    /// exited. Reported by hosts to pages, never sent to a backend.
    pub const BACKEND_EXITED: &str = "plugin.backend.exited";

    // Cross-plugin relay (`lithe/host/functions/*`). Each
    // refusal has its own code and number, so a caller can branch on either.

    /// The caller's manifest does not declare a call to this function.
    pub const NOT_DECLARED: &str = "plugin.function.notDeclared";
    /// The plugin that should provide the function does not export it, or
    /// has not registered it with its running backend.
    pub const NOT_EXPORTED: &str = "plugin.function.notExported";
    /// The providing plugin is not installed or not enabled, or was disabled
    /// or removed while the call was running.
    pub const PROVIDER_DISABLED: &str = "plugin.function.providerDisabled";
    /// The caller declared another contract version than the provider exports.
    pub const VERSION_MISMATCH: &str = "plugin.function.versionMismatch";
    /// The provider is already on the call chain, so the call would come
    /// back to a plugin that is waiting for it (including a plugin calling
    /// itself).
    pub const CALL_CYCLE: &str = "plugin.function.callCycle";
    /// The call chain is longer than the depth limit.
    pub const DEPTH_EXCEEDED: &str = "plugin.function.depthExceeded";
    /// The calling plugin already has the most relayed calls it may have
    /// running at once.
    pub const TOO_MANY_CALLS: &str = "plugin.function.tooManyCalls";
    /// The relayed params or result exceed the relay's byte limit.
    pub const PAYLOAD_TOO_LARGE: &str = "plugin.function.payloadTooLarge";
    /// The provider's backend could not serve the call: it did not start in
    /// time, exited, or withdrew the function while the call ran.
    pub const PROVIDER_UNAVAILABLE: &str = "plugin.function.providerUnavailable";

    // Channels between two plugins (`lithe/host/channels/*`). `didClose`
    // carries the same codes as the reason a channel ended.

    /// The calling plugin, or the plugin it names, neither offers nor extends
    /// the extension point, or both are on the same side of it.
    pub const CHANNEL_NOT_DECLARED: &str = "plugin.channel.notDeclared";
    /// The other plugin is not installed or not enabled, or stopped being so
    /// while the channel was open.
    pub const CHANNEL_PEER_DISABLED: &str = "plugin.channel.peerDisabled";
    /// One plugin extends the point in a version the other does not offer.
    pub const CHANNEL_VERSION_MISMATCH: &str = "plugin.channel.versionMismatch";
    /// The other plugin's backend did not start in time, or its process ended.
    pub const CHANNEL_PEER_UNAVAILABLE: &str = "plugin.channel.peerUnavailable";
    /// The channel is not open: one of its ends closed it, or this backend
    /// never had it.
    pub const CHANNEL_CLOSED: &str = "plugin.channel.closed";
}

#[cfg(test)]
mod tests {
    //! Golden cases from `shared/plugins/contract/v1/fixtures/backend/function-protocol.json`.
    //! Timing behavior (cancellation, deadlines, late replies, revocation of a
    //! running call) is covered against a scripted backend in the engine tests.

    use super::*;

    const FIXTURE: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/backend/function-protocol.json"
    ));

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE).expect("the function-protocol fixture is JSON")
    }

    fn cases(section: &str) -> Vec<Value> {
        fixture()[section]
            .as_array()
            .unwrap_or_else(|| panic!("fixture section {section} is missing"))
            .clone()
    }

    fn id_set(value: &Value) -> BTreeSet<String> {
        value
            .as_array()
            .expect("an ID list")
            .iter()
            .map(|id| id.as_str().expect("a string ID").to_string())
            .collect()
    }

    fn name(case: &Value) -> &str {
        case["name"].as_str().expect("every case is named")
    }

    #[test]
    fn the_offer_matches_the_fixture() {
        let fixture = fixture();
        let (key, offer) = client_experimental_capabilities();
        assert_eq!(fixture["protocol"], key);
        assert_eq!(fixture["offer"], offer);
    }

    #[test]
    fn negotiation_follows_the_fixture() {
        for case in cases("negotiation") {
            let negotiated = negotiate(&case["capabilities"]);
            let expected = &case["expected"];
            match expected["functions"].as_array() {
                Some(_) => assert_eq!(
                    negotiated,
                    Some((
                        expected["version"].as_u64().unwrap_or(0),
                        id_set(&expected["functions"])
                    )),
                    "{}",
                    name(&case)
                ),
                None => assert_eq!(negotiated, None, "{}", name(&case)),
            }
        }
    }

    #[test]
    fn registration_follows_the_fixture() {
        for case in cases("registration") {
            let current = id_set(&case["registered"]);
            let params = case.get("params");
            let expected = &case["expected"];
            let outcome = match case["method"].as_str() {
                Some(REGISTER_METHOD) => {
                    apply_registration(&current, params).map(|registry| (registry, Vec::new()))
                }
                Some(UNREGISTER_METHOD) => apply_unregistration(&current, params),
                other => panic!("{}: unknown method {other:?}", name(&case)),
            };
            if expected["status"] == "accepted" {
                let (registry, removed) =
                    outcome.unwrap_or_else(|reason| panic!("{}: {reason}", name(&case)));
                assert_eq!(registry, id_set(&expected["functions"]), "{}", name(&case));
                let expected_removed: Vec<String> =
                    id_set(&expected["removed"]).into_iter().collect();
                assert_eq!(removed, expected_removed, "{}", name(&case));
            } else {
                assert_eq!(expected["code"], codes::INVALID_REGISTRATION);
                assert!(outcome.is_err(), "{} should be refused", name(&case));
            }
        }
    }

    #[test]
    fn invocation_planning_follows_the_fixture() {
        for case in cases("invocations") {
            let session = &case["session"];
            let functions = id_set(&session["functions"]);
            let reference: FunctionReference =
                serde_json::from_value(case["request"]["function"].clone())
                    .unwrap_or_else(|error| panic!("{}: {error}", name(&case)));
            let planned = plan_invocation(
                &FunctionSession {
                    plugin_id: session["pluginID"].as_str(),
                    negotiated: session["negotiated"].as_bool().unwrap_or(false),
                    functions: &functions,
                },
                &reference,
                "operation-1",
                &case["request"]["params"],
            );
            let expected = &case["expected"];
            if expected["status"] == "sent" {
                let params = planned.unwrap_or_else(|error| panic!("{}: {error:?}", name(&case)));
                assert_eq!(expected["method"], INVOKE_METHOD, "{}", name(&case));
                assert_eq!(params, expected["params"], "{}", name(&case));
            } else {
                let error = planned.expect_err(name(&case));
                assert_eq!(
                    error.details.as_deref(),
                    expected["code"].as_str(),
                    "{}",
                    name(&case)
                );
            }
        }
    }

    #[test]
    fn outcomes_follow_the_fixture() {
        for case in cases("outcomes") {
            let expected = &case["expected"];
            match invocation_outcome(&case["response"]) {
                Ok(result) => assert_eq!(result, expected["result"], "{}", name(&case)),
                Err(failure) => {
                    let error = &expected["error"];
                    assert_eq!(failure.code, error["code"], "{}", name(&case));
                    assert_eq!(failure.message, error["message"], "{}", name(&case));
                    assert_eq!(
                        failure.plugin_error_code.as_deref(),
                        error["pluginErrorCode"].as_str(),
                        "{}",
                        name(&case)
                    );
                }
            }
        }
    }

    #[test]
    fn progress_follows_the_fixture() {
        for case in cases("progress") {
            let parsed = parse_progress(case.get("params"));
            let expected = &case["expected"];
            if expected.is_null() {
                assert_eq!(parsed, None, "{}", name(&case));
            } else {
                assert_eq!(
                    parsed,
                    Some(FunctionProgress {
                        operation_id: expected["operationID"].as_str().unwrap().to_string(),
                        message: expected["message"].as_str().map(ToString::to_string),
                        percentage: expected["percentage"].as_u64(),
                    }),
                    "{}",
                    name(&case)
                );
            }
        }
    }

    #[test]
    fn backend_requests_follow_the_fixture() {
        for case in cases("backendRequests") {
            assert_eq!(
                refused_backend_request(case["method"].as_str().unwrap()),
                case["expected"]["code"].as_str(),
                "{}",
                name(&case)
            );
        }
    }

    #[test]
    fn host_requests_follow_the_fixture() {
        for case in cases("hostRequests") {
            let granted: BTreeSet<String> = id_set(&case["hostServices"]);
            let outcome = host_request(
                case["method"].as_str().unwrap(),
                case.get("params"),
                Some(0),
                &granted,
            );
            let expected = &case["expected"];
            if expected["relay"].as_bool() == Some(true) {
                assert_eq!(outcome, Ok(HostRoute::Relay), "{}", name(&case));
                continue;
            }
            if let Some(service) = expected["forward"].as_str() {
                assert_eq!(
                    outcome,
                    Ok(HostRoute::Forward(
                        HOST_METHODS
                            .iter()
                            .map(|entry| entry.service)
                            .find(|known| *known == service)
                            .expect("a known service")
                    )),
                    "{}",
                    name(&case)
                );
                continue;
            }
            match expected.get("answer") {
                Some(answer) => {
                    assert_eq!(
                        outcome,
                        Ok(HostRoute::Answer(answer.clone())),
                        "{}",
                        name(&case)
                    )
                }
                None => {
                    let refusal = outcome.expect_err(name(&case));
                    assert_eq!(refusal.code, expected["code"], "{}", name(&case));
                    assert_eq!(refusal.rpc_code, expected["rpcCode"], "{}", name(&case));
                    assert_eq!(
                        refusal.details.as_ref(),
                        expected.get("details"),
                        "{}",
                        name(&case)
                    );
                }
            }
        }
    }

    #[test]
    fn invocation_contexts_follow_the_fixture() {
        for case in cases("invocationContexts") {
            let mut params = case["params"].clone();
            let outcome = attach_context(&mut params, case.get("context"));
            let expected = &case["expected"];
            match expected["code"].as_str() {
                Some(code) => assert_eq!(
                    outcome.expect_err(name(&case)).details.as_deref(),
                    Some(code),
                    "{}",
                    name(&case)
                ),
                None => {
                    outcome.unwrap_or_else(|error| panic!("{}: {error:?}", name(&case)));
                    assert_eq!(params, expected["params"], "{}", name(&case));
                }
            }
        }
    }

    #[test]
    fn invocation_callers_follow_the_fixture() {
        for case in cases("invocationCallers") {
            let mut params = case["params"].clone();
            attach_caller(&mut params, case["caller"].as_str());
            assert_eq!(params, case["expected"]["params"], "{}", name(&case));
        }
    }

    #[test]
    fn relay_errors_follow_the_fixture() {
        for case in cases("relayErrors")
            .into_iter()
            .chain(cases("channelErrors"))
        {
            let code = case["code"].as_str().unwrap();
            assert_eq!(host_rpc_code(code), case["rpcCode"], "{}", name(&case));
        }
    }

    /// Every failure a relayed call can end with has its own number, so a
    /// caller can branch on either the string or the number.
    #[test]
    fn relay_refusals_have_distinct_numbers() {
        let relay_codes = [
            codes::FAILED,
            codes::INVALID_RESULT,
            codes::NOT_DECLARED,
            codes::NOT_EXPORTED,
            codes::PROVIDER_DISABLED,
            codes::VERSION_MISMATCH,
            codes::CALL_CYCLE,
            codes::DEPTH_EXCEEDED,
            codes::TOO_MANY_CALLS,
            codes::PAYLOAD_TOO_LARGE,
            codes::PROVIDER_UNAVAILABLE,
            codes::CHANNEL_NOT_DECLARED,
            codes::CHANNEL_PEER_DISABLED,
            codes::CHANNEL_VERSION_MISMATCH,
            codes::CHANNEL_PEER_UNAVAILABLE,
            codes::CHANNEL_CLOSED,
        ];
        let numbers: BTreeSet<i64> = relay_codes.iter().map(|code| host_rpc_code(code)).collect();
        assert_eq!(numbers.len(), relay_codes.len());
        assert!(!numbers.contains(&-32603));
    }

    /// The relay's discovery and invocation requests are not the recursive
    /// call: a backend cannot send `lithe/function/invoke`.
    #[test]
    fn relay_methods_do_not_weaken_the_recursive_call_refusal() {
        assert_eq!(
            refused_backend_request(INVOKE_METHOD),
            Some(codes::RECURSIVE_CALL)
        );
        assert_eq!(
            refused_backend_request("lithe/build/model"),
            Some(codes::RECURSIVE_CALL)
        );
    }

    #[test]
    fn host_failures_follow_the_fixture() {
        for case in cases("hostFailures") {
            let (code, rpc_code) = host_failure(case["code"].as_str());
            assert_eq!(code, case["expected"]["code"], "{}", name(&case));
            assert_eq!(rpc_code, case["expected"]["rpcCode"], "{}", name(&case));
        }
    }

    #[test]
    fn host_notifications_follow_the_fixture() {
        for case in cases("hostNotifications") {
            let granted: BTreeSet<String> = case["hostServices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|service| service.as_str().unwrap().to_string())
                .collect();
            let outcome = host_notification(
                case["method"].as_str().unwrap(),
                &case["params"],
                Some(0),
                &granted,
            );
            let expected = &case["expected"];
            match expected["code"].as_str() {
                Some(code) => assert_eq!(
                    outcome.expect_err(name(&case)).details.as_deref(),
                    Some(code),
                    "{}",
                    name(&case)
                ),
                None => assert_eq!(
                    outcome.unwrap_or_else(|error| panic!("{}: {error:?}", name(&case))),
                    expected["delivered"].as_bool().unwrap(),
                    "{}",
                    name(&case)
                ),
            }
        }
    }

    /// Details pass only as a bounded object, so a host cannot hand a
    /// backend an unbounded or untyped payload through a failure.
    #[test]
    fn host_failure_details_are_a_bounded_object() {
        let details = json!({ "currentVersion": 7 });
        assert_eq!(bounded_host_details(Some(&details)), Some(details));
        assert_eq!(bounded_host_details(Some(&json!("text"))), None);
        let oversized = json!({ "text": "x".repeat(MAX_HOST_DETAILS_BYTES) });
        assert_eq!(bounded_host_details(Some(&oversized)), None);
        assert_eq!(bounded_host_details(None), None);
    }

    /// An oversized notification is refused before it reaches a backend.
    #[test]
    fn host_notifications_are_bounded() {
        let params = json!({
            "subscriptionID": "s1",
            "sequence": 1,
            "event": { "text": "x".repeat(MAX_HOST_NOTIFICATION_BYTES) }
        });
        let refusal = host_notification(SUBSCRIPTIONS_NOTIFY, &params, Some(0), &BTreeSet::new())
            .expect_err("the notification is too large");
        assert_eq!(refusal.details.as_deref(), Some(codes::HOST_INVALID_PARAMS));
    }

    /// A backend that negotiated no protocol version is offered no host
    /// service and receives no host notification, whatever it was granted.
    #[test]
    fn an_un_negotiated_backend_gets_no_host_services() {
        let granted = BTreeSet::from([HOST_SERVICE_WORKSPACE.to_string()]);
        let refusal = host_request(GET_CAPABILITIES, None, None, &granted)
            .expect_err("no negotiated version");
        assert_eq!(refusal.code, codes::HOST_UNAVAILABLE);
        assert_eq!(refusal.rpc_code, -32601);
        assert!(host_request(GET_CAPABILITIES, None, Some(0), &granted).is_ok());
        let params = json!({ "subscriptionID": "s1", "sequence": 1, "event": {} });
        assert!(
            !host_notification(SUBSCRIPTIONS_NOTIFY, &params, None, &granted)
                .expect("a well-formed notification is skipped, not refused")
        );
        assert!(
            host_notification(SUBSCRIPTIONS_NOTIFY, &params, Some(0), &granted)
                .expect("a negotiated backend receives it")
        );
    }

    /// Adding a workflow method must not turn it into a metadata grant.
    #[test]
    fn workspace_actions_are_discovered_individually() {
        let metadata =
            capabilities_answer(0, &BTreeSet::from([HOST_SERVICE_WORKSPACE.to_string()]));
        for (service, method) in [
            ("workspace", WORKSPACE_REQUEST_TRUST),
            ("workspace", WORKSPACE_OPEN_FOLDER),
            ("editor", EDITOR_SHOW_WORKSPACE_CHANGES),
            ("window", WINDOW_OPEN_SETTINGS),
            ("window", WINDOW_SET_VIEW_BADGE),
            ("settings", SETTINGS_WATCH),
        ] {
            assert!(is_host_grant(method));
            assert!(!metadata["services"][service]["methods"]
                .as_array()
                .is_some_and(|list| list.contains(&json!(method))));
            let grants = BTreeSet::from([method.to_string()]);
            let answer = capabilities_answer(0, &grants);
            assert_eq!(answer["services"][service]["methods"], json!([method]));
            if method == SETTINGS_WATCH {
                assert_eq!(
                    answer["services"][service]["notifications"],
                    json!(["lithe/host/settings/didChange"])
                );
                let params =
                    json!({"context":{"contextID":"w1","generation":1},"revision":1,"values":{}});
                assert!(!host_notification(
                    "lithe/host/settings/didChange",
                    &params,
                    None,
                    &grants
                )
                .unwrap());
            }
        }
    }

    /// Capability discovery lists only what the session may call.
    #[test]
    fn capabilities_list_only_granted_services() {
        let granted = BTreeSet::from([HOST_SERVICE_WORKSPACE.to_string()]);
        let answer = capabilities_answer(0, &granted);
        let services = answer["services"].as_object().expect("services");
        assert!(services.contains_key(HOST_SERVICE_WORKSPACE));
        assert!(services.contains_key(HOST_SERVICE_HOST));
        assert!(services.contains_key(HOST_SERVICE_SUBSCRIPTIONS));
        assert!(!services.contains_key(HOST_SERVICE_CREDENTIALS));
    }

    /// Every grantable service has at least one method, so a grant never
    /// admits nothing.
    #[test]
    fn grantable_services_have_methods() {
        for service in GRANTABLE_HOST_SERVICES {
            assert!(
                HOST_METHODS.iter().any(|entry| entry.service == *service),
                "{service}"
            );
        }
    }

    /// The secret bound is inclusive and measured in UTF-8 bytes.
    #[test]
    fn credential_secrets_are_bounded() {
        let granted = BTreeSet::from([HOST_SERVICE_CREDENTIALS.to_string()]);
        let set = |secret: String| {
            host_request(
                CREDENTIALS_SET,
                Some(&json!({ "key": "k", "secret": secret })),
                Some(0),
                &granted,
            )
        };
        assert!(set("x".repeat(MAX_CREDENTIAL_SECRET_BYTES)).is_ok());
        assert_eq!(
            set("x".repeat(MAX_CREDENTIAL_SECRET_BYTES + 1))
                .unwrap_err()
                .code,
            codes::HOST_INVALID_PARAMS
        );
    }

    /// Snapshot reads are separately granted and may name only bounded opaque references.
    #[test]
    fn keymap_snapshot_host_requests_require_grants_and_bounded_references() {
        let method = "lithe/host/keymapImport/readChunk";
        let granted = BTreeSet::from([method.to_string()]);
        let valid = json!({ "snapshotID": "abc-123", "providerID": "editor", "fileID": "file-1", "offset": 0, "maximumBytes": 131072 });
        assert!(matches!(
            host_request(method, Some(&valid), Some(0), &granted),
            Ok(HostRoute::Forward("keymapImport"))
        ));
        assert!(host_request(method, Some(&valid), Some(0), &BTreeSet::new()).is_err());
        for invalid in [
            json!({ "snapshotID": "../private", "providerID": "editor", "fileID": "file-1", "offset": 0, "maximumBytes": 1 }),
            json!({ "snapshotID": "abc", "providerID": "editor", "fileID": "file-1", "offset": 0, "maximumBytes": 131073 }),
            json!({ "snapshotID": "abc", "providerID": "editor", "fileID": "file-1", "offset": -1, "maximumBytes": 1 }),
            json!({ "snapshotID": "abc", "providerID": "editor", "fileID": "file-1", "offset": 0, "maximumBytes": 1, "path": "/private" }),
        ] {
            assert!(host_request(method, Some(&invalid), Some(0), &granted).is_err());
        }
        let list = "lithe/host/keymapImport/listInputs";
        let list_grant = BTreeSet::from([list.to_string()]);
        assert!(host_request(
            list,
            Some(&json!({ "snapshotID": "abc", "providerID": "editor" })),
            Some(0),
            &list_grant
        )
        .is_ok());
        assert!(host_request(
            list,
            Some(&json!({ "snapshotID": "abc", "providerID": "editor", "path": "secret" })),
            Some(0),
            &list_grant
        )
        .is_err());
    }

    /// `workspace.metadata` admits `getHostPaths` and `retain` as method
    /// grants of their own, and one `getHostPaths` request names at most 256
    /// root IDs (plan API-40, API-05).
    #[test]
    fn host_paths_are_a_method_grant_with_bounded_root_ids() {
        assert_eq!(
            methods_for_permission("workspace.metadata"),
            [WORKSPACE_GET_HOST_PATHS, WORKSPACE_RETAIN]
        );
        assert!(is_host_grant(WORKSPACE_GET_HOST_PATHS));
        assert!(is_host_grant(WORKSPACE_RETAIN));
        let granted = BTreeSet::from([
            HOST_SERVICE_WORKSPACE.to_string(),
            WORKSPACE_GET_HOST_PATHS.to_string(),
        ]);
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let root_ids =
            |count: usize| -> Vec<String> { (0..count).map(|i| format!("r{i}")).collect() };
        let request = |count| {
            host_request(
                WORKSPACE_GET_HOST_PATHS,
                Some(&json!({ "context": context, "rootIDs": root_ids(count) })),
                Some(0),
                &granted,
            )
        };
        assert_eq!(
            request(MAX_HOST_PATH_ROOTS),
            Ok(HostRoute::Forward(HOST_SERVICE_WORKSPACE))
        );
        assert_eq!(
            request(MAX_HOST_PATH_ROOTS + 1).unwrap_err().code,
            codes::HOST_INVALID_PARAMS
        );
        // The method is not part of the `workspace` service's methods, so a
        // session granted only the service never learns it exists.
        let capabilities =
            capabilities_answer(0, &BTreeSet::from([HOST_SERVICE_WORKSPACE.to_string()]));
        assert!(!capabilities.to_string().contains(WORKSPACE_GET_HOST_PATHS));
        let capabilities = capabilities_answer(0, &granted);
        assert!(capabilities["services"][HOST_SERVICE_WORKSPACE]["methods"]
            .as_array()
            .unwrap()
            .contains(&json!(WORKSPACE_GET_HOST_PATHS)));
    }

    /// `workspace/retain` is granted by `workspace.metadata` as its own method
    /// grant, routes to `workspace`, and takes only `{ context }` (plan API-05).
    #[test]
    fn workspace_retain_is_a_method_grant_with_context_only() {
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let service_only = BTreeSet::from([HOST_SERVICE_WORKSPACE.to_string()]);
        assert_eq!(
            host_request(
                WORKSPACE_RETAIN,
                Some(&json!({ "context": context })),
                Some(0),
                &service_only,
            )
            .unwrap_err()
            .code,
            codes::HOST_PERMISSION_DENIED
        );
        assert!(!capabilities_answer(0, &service_only)
            .to_string()
            .contains(WORKSPACE_RETAIN));

        let granted = BTreeSet::from([
            HOST_SERVICE_WORKSPACE.to_string(),
            WORKSPACE_RETAIN.to_string(),
        ]);
        assert!(
            capabilities_answer(0, &granted)["services"][HOST_SERVICE_WORKSPACE]["methods"]
                .as_array()
                .unwrap()
                .contains(&json!(WORKSPACE_RETAIN))
        );
        assert_eq!(
            host_request(
                WORKSPACE_RETAIN,
                Some(&json!({ "context": context })),
                Some(0),
                &granted,
            ),
            Ok(HostRoute::Forward(HOST_SERVICE_WORKSPACE))
        );
        for invalid in [
            json!({}),
            json!({ "context": { "contextID": "w-3f2a" } }),
            json!({ "context": { "contextID": "../bad", "generation": 1 } }),
            json!({ "context": { "contextID": "w-3f2a", "generation": 0 } }),
        ] {
            let refusal = host_request(WORKSPACE_RETAIN, Some(&invalid), Some(0), &granted)
                .expect_err("invalid retain params must fail");
            assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS, "{invalid}");
            assert_eq!(refusal.rpc_code, -32602, "{invalid}");
        }
        let refusal = host_request(
            WORKSPACE_RETAIN,
            Some(&json!({ "context": context, "reason": "mcp" })),
            Some(0),
            &granted,
        )
        .expect_err("unknown retain option must fail");
        assert_eq!(refusal.code, codes::HOST_UNSUPPORTED_OPTION);
        assert_eq!(
            refusal.rpc_code,
            host_rpc_code(codes::HOST_UNSUPPORTED_OPTION)
        );
        assert_eq!(refusal.details, Some(json!({ "option": "reason" })));
    }

    /// The recent projects methods are grants of their own (plan API-05):
    /// read and write are separate, the aggregate workspace grant admits
    /// neither, and edit/setCapacity keep the reducer's bounds.
    #[test]
    fn recent_projects_methods_are_separate_read_and_write_grants() {
        assert_eq!(
            methods_for_permission("workspace.recentProjects.read"),
            [WORKSPACE_RECENT_PROJECTS_LIST]
        );
        assert_eq!(
            methods_for_permission("workspace.recentProjects.write"),
            [
                WORKSPACE_RECENT_PROJECTS_EDIT,
                WORKSPACE_RECENT_PROJECTS_SET_CAPACITY
            ]
        );
        let read = BTreeSet::from([WORKSPACE_RECENT_PROJECTS_LIST.to_string()]);
        let write = BTreeSet::from([
            WORKSPACE_RECENT_PROJECTS_EDIT.to_string(),
            WORKSPACE_RECENT_PROJECTS_SET_CAPACITY.to_string(),
        ]);
        // list takes no options.
        assert_eq!(
            host_request(
                WORKSPACE_RECENT_PROJECTS_LIST,
                Some(&json!({})),
                Some(0),
                &read
            ),
            Ok(HostRoute::Forward(HOST_SERVICE_WORKSPACE))
        );
        assert_eq!(
            host_request(
                WORKSPACE_RECENT_PROJECTS_LIST,
                Some(&json!({"x": 1})),
                Some(0),
                &read
            )
            .unwrap_err()
            .code,
            codes::HOST_UNSUPPORTED_OPTION
        );
        // A read grant never admits a write.
        assert_eq!(
            host_request(
                WORKSPACE_RECENT_PROJECTS_EDIT,
                Some(&json!({"operations": [{"op": "remove", "paths": ["/p/a"]}]})),
                Some(0),
                &read
            )
            .unwrap_err()
            .code,
            codes::HOST_PERMISSION_DENIED
        );
        // edit needs a non-empty operations array; dryRun is an optional bool.
        let edit = |params: Value| {
            host_request(
                WORKSPACE_RECENT_PROJECTS_EDIT,
                Some(&params),
                Some(0),
                &write,
            )
        };
        assert!(edit(json!({"operations": [{"op": "upsert", "entries": [{"path": "/p/a", "lastOpenedAt": 1}]}], "dryRun": true})).is_ok());
        assert_eq!(
            edit(json!({"operations": []})).unwrap_err().code,
            codes::HOST_INVALID_PARAMS
        );
        assert_eq!(
            edit(json!({})).unwrap_err().code,
            codes::HOST_INVALID_PARAMS
        );
        assert_eq!(
            edit(json!({"operations": [{"op": "remove", "paths": ["/p/a"]}], "dryRun": "yes"}))
                .unwrap_err()
                .code,
            codes::HOST_INVALID_PARAMS
        );
        // setCapacity is 1-200.
        let cap = |params: Value| {
            host_request(
                WORKSPACE_RECENT_PROJECTS_SET_CAPACITY,
                Some(&params),
                Some(0),
                &write,
            )
        };
        assert!(cap(json!({"capacity": 1})).is_ok());
        assert!(cap(json!({"capacity": MAX_RECENT_PROJECT_CAPACITY, "dryRun": true})).is_ok());
        assert_eq!(
            cap(json!({"capacity": 0})).unwrap_err().code,
            codes::HOST_INVALID_PARAMS
        );
        assert_eq!(
            cap(json!({"capacity": MAX_RECENT_PROJECT_CAPACITY + 1}))
                .unwrap_err()
                .code,
            codes::HOST_INVALID_PARAMS
        );
        // The aggregate workspace service grants none of the three.
        let capabilities =
            capabilities_answer(0, &BTreeSet::from([HOST_SERVICE_WORKSPACE.to_string()]));
        let text = capabilities.to_string();
        assert!(!text.contains(WORKSPACE_RECENT_PROJECTS_LIST));
        assert!(!text.contains(WORKSPACE_RECENT_PROJECTS_EDIT));
        let granted: BTreeSet<String> = read.union(&write).cloned().collect();
        let capabilities = capabilities_answer(0, &granted);
        let methods = capabilities["services"][HOST_SERVICE_WORKSPACE]["methods"]
            .as_array()
            .unwrap();
        assert!(methods.contains(&json!(WORKSPACE_RECENT_PROJECTS_LIST)));
        assert!(methods.contains(&json!(WORKSPACE_RECENT_PROJECTS_EDIT)));
        assert!(methods.contains(&json!(WORKSPACE_RECENT_PROJECTS_SET_CAPACITY)));
    }

    /// Saving and file changes are method grants of their own (plan
    /// API-11): a session granted the `workspace` service, or only reading,
    /// never writes, and each new failure code has a number of its own.
    fn file_change_refusal(method: &str, params: Value) -> Option<&'static str> {
        let granted = BTreeSet::from([method.to_string()]);
        host_request(method, Some(&params), Some(0), &granted)
            .err()
            .map(|refusal| refusal.code)
    }

    #[test]
    fn file_changes_name_one_spelling_of_one_root() {
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let create = "lithe/host/workspace/create";
        let with_path = |path: &str| json!({ "context": context, "resource": { "rootID": "r0", "path": path }, "kind": "directory" });
        for path in ["src", "src/main.rs", ".config/a b"] {
            assert_eq!(file_change_refusal(create, with_path(path)), None, "{path}");
        }
        let too_long = "a/".repeat(2048) + "b";
        for path in [
            "",
            "/a",
            "a//b",
            "./a",
            "a/",
            "a/../b",
            "..",
            too_long.as_str(),
        ] {
            assert_eq!(
                file_change_refusal(create, with_path(path)),
                Some(codes::HOST_INVALID_PARAMS),
                "{path}"
            );
        }
        for resource in [
            json!({ "rootID": "r0" }),
            json!({ "rootID": "", "path": "a" }),
            json!({ "rootID": "r0", "path": "a", "extra": true }),
            json!("r0/a"),
        ] {
            assert_eq!(
                file_change_refusal(
                    create,
                    json!({ "context": context, "resource": resource, "kind": "directory" })
                ),
                Some(codes::HOST_INVALID_PARAMS),
                "{resource}"
            );
        }
        assert_eq!(
            file_change_refusal(
                "lithe/host/workspace/trash",
                json!({ "resource": { "rootID": "r0", "path": "a" } })
            ),
            Some(codes::HOST_INVALID_PARAMS)
        );
        assert_eq!(
            file_change_refusal(
                "lithe/host/workspace/trash",
                json!({ "context": context, "resource": { "rootID": "r0", "path": "a" }, "permanent": true })
            ),
            Some(codes::HOST_UNSUPPORTED_OPTION)
        );
    }

    #[test]
    fn a_move_stays_in_its_root_and_outside_its_source() {
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let resource = json!({ "rootID": "r0", "path": "src" });
        for method in ["lithe/host/workspace/rename", "lithe/host/workspace/copy"] {
            let moving = |target: Value| json!({ "context": context, "resource": resource, "target": target });
            for path in ["lib", "src2", "source/src", "SRC"] {
                assert_eq!(
                    file_change_refusal(method, moving(json!({ "rootID": "r0", "path": path }))),
                    None,
                    "{method} {path}"
                );
            }
            // The same path is the disk's `alreadyExists`, not malformed.
            assert_eq!(
                file_change_refusal(method, moving(json!({ "rootID": "r0", "path": "src" }))),
                None
            );
            for target in [
                json!({ "rootID": "r0", "path": "src/inner" }),
                json!({ "rootID": "r1", "path": "lib" }),
                json!({ "rootID": "r0", "path": "" }),
            ] {
                assert_eq!(
                    file_change_refusal(method, moving(target.clone())),
                    Some(codes::HOST_INVALID_PARAMS),
                    "{method} {target}"
                );
            }
            assert_eq!(
                file_change_refusal(method, json!({ "context": context, "resource": resource })),
                Some(codes::HOST_INVALID_PARAMS)
            );
        }
    }

    #[test]
    fn a_created_entry_takes_the_fields_of_its_kind() {
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let create = |fields: Value| {
            let mut params =
                json!({ "context": context, "resource": { "rootID": "r0", "path": "a" } });
            for (key, value) in fields.as_object().expect("fields") {
                params[key] = value.clone();
            }
            file_change_refusal("lithe/host/workspace/create", params)
        };
        for fields in [
            json!({ "kind": "file" }),
            json!({ "kind": "file", "text": "" }),
            json!({ "kind": "file", "text": "x".repeat(MAX_CREATED_FILE_TEXT_BYTES) }),
            json!({ "kind": "directory" }),
            json!({ "kind": "symlink", "linkTarget": "../outside/file.txt" }),
            json!({ "kind": "symlink", "linkTarget": "/absolute/path" }),
        ] {
            assert_eq!(create(fields.clone()), None, "{fields}");
        }
        for fields in [
            json!({}),
            json!({ "kind": "hardlink" }),
            json!({ "kind": "file", "text": 1 }),
            json!({ "kind": "file", "linkTarget": "x" }),
            json!({ "kind": "directory", "text": "" }),
            json!({ "kind": "directory", "linkTarget": "x" }),
            json!({ "kind": "symlink" }),
            json!({ "kind": "symlink", "linkTarget": "" }),
            json!({ "kind": "symlink", "linkTarget": "a\u{0}b" }),
            json!({ "kind": "symlink", "linkTarget": "x".repeat(MAX_FILE_CHANGE_PATH_BYTES + 1) }),
            json!({ "kind": "symlink", "linkTarget": "x", "text": "" }),
        ] {
            assert_eq!(
                create(fields.clone()),
                Some(codes::HOST_INVALID_PARAMS),
                "{fields}"
            );
        }
        let oversized = "x".repeat(MAX_CREATED_FILE_TEXT_BYTES + 1);
        let granted = BTreeSet::from(["lithe/host/workspace/create".to_string()]);
        let refusal = host_request(
            "lithe/host/workspace/create",
            Some(&json!({ "context": context, "resource": { "rootID": "r0", "path": "a" }, "kind": "file", "text": oversized })),
            Some(0),
            &granted,
        )
        .unwrap_err();
        assert_eq!(refusal.code, codes::HOST_LIMIT_EXCEEDED);
        assert_eq!(refusal.rpc_code, host_rpc_code(codes::HOST_LIMIT_EXCEEDED));
    }

    #[test]
    fn a_save_names_a_document_and_save_as_a_new_path() {
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let save = "lithe/host/documents/save";
        let save_as = "lithe/host/documents/saveAs";
        let close = "lithe/host/documents/close";
        let watch = "lithe/host/documents/watch";
        let target = json!({ "rootID": "r0", "path": "copy.txt" });
        for (method, params) in [
            (save, json!({ "context": context, "documentID": "d1" })),
            (
                save,
                json!({ "context": context, "documentID": "d1", "expectedVersion": 4 }),
            ),
            (
                save_as,
                json!({ "context": context, "documentID": "d1", "target": target }),
            ),
            (close, json!({ "context": context, "documentID": "d1" })),
            (watch, json!({ "context": context, "documentID": "d1" })),
        ] {
            assert_eq!(
                file_change_refusal(method, params.clone()),
                None,
                "{method} {params}"
            );
        }
        for (method, params) in [
            (save, json!({ "context": context })),
            (save, json!({ "context": context, "documentID": "" })),
            (
                save,
                json!({ "context": context, "documentID": "d1", "expectedVersion": -1 }),
            ),
            (save_as, json!({ "context": context, "documentID": "d1" })),
            (
                save_as,
                json!({ "context": context, "documentID": "d1", "target": { "rootID": "r0", "path": "../x" } }),
            ),
            (close, json!({ "documentID": "d1" })),
            (watch, json!({ "documentID": "d1" })),
            (watch, json!({ "context": context })),
        ] {
            assert_eq!(
                file_change_refusal(method, params.clone()),
                Some(codes::HOST_INVALID_PARAMS),
                "{method} {params}"
            );
        }
        assert_eq!(
            file_change_refusal(
                close,
                json!({ "context": context, "documentID": "d1", "force": true })
            ),
            Some(codes::HOST_UNSUPPORTED_OPTION)
        );
    }

    #[test]
    fn a_snapshot_continues_only_the_version_it_began() {
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let snapshot = |fields: Value| {
            let mut params = json!({ "context": context, "documentID": "d1" });
            params
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            file_change_refusal("lithe/host/documents/getSnapshot", params)
        };
        for fields in [
            json!({}),
            json!({ "expectedVersion": 4 }),
            json!({ "offset": 0 }),
            json!({ "offset": 131072, "expectedVersion": 4 }),
        ] {
            assert_eq!(snapshot(fields.clone()), None, "{fields}");
        }
        for fields in [
            json!({ "documentID": "" }),
            json!({ "offset": -1, "expectedVersion": 4 }),
            json!({ "offset": "0" }),
            json!({ "offset": 1.5, "expectedVersion": 4 }),
            json!({ "offset": 131072 }),
        ] {
            assert_eq!(
                snapshot(fields.clone()),
                Some(codes::HOST_INVALID_PARAMS),
                "{fields}"
            );
        }
        assert_eq!(
            snapshot(json!({ "maximumBytes": 10 })),
            Some(codes::HOST_UNSUPPORTED_OPTION)
        );
    }

    #[test]
    fn saves_and_file_changes_are_method_grants_of_their_own() {
        assert_eq!(
            methods_for_permission(PERMISSION_DOCUMENTS_SAVE),
            [
                "lithe/host/documents/save",
                "lithe/host/documents/saveAs",
                "lithe/host/documents/close",
            ]
        );
        let writes = methods_for_permission(PERMISSION_WORKSPACE_FILES_WRITE);
        assert_eq!(
            writes,
            [
                "lithe/host/workspace/create",
                "lithe/host/workspace/rename",
                "lithe/host/workspace/copy",
                "lithe/host/workspace/trash",
            ]
        );
        let context = json!({ "contextID": "w-3f2a", "generation": 2 });
        let resource = json!({ "rootID": "r0", "path": "a.txt" });
        let target = json!({ "rootID": "r0", "path": "b.txt" });
        let reading = BTreeSet::from([
            HOST_SERVICE_WORKSPACE.to_string(),
            "lithe/host/workspace/readFile".to_string(),
        ]);
        for method in &writes {
            assert!(is_host_grant(method), "{method}");
            let params = match *method {
                "lithe/host/workspace/create" => {
                    json!({ "context": context, "resource": resource, "kind": "file" })
                }
                "lithe/host/workspace/trash" => json!({ "context": context, "resource": resource }),
                _ => json!({ "context": context, "resource": resource, "target": target }),
            };
            assert_eq!(
                host_request(method, Some(&params), Some(0), &reading)
                    .unwrap_err()
                    .code,
                codes::HOST_PERMISSION_DENIED,
                "{method}"
            );
            let granted = BTreeSet::from([method.to_string()]);
            assert_eq!(
                host_request(method, Some(&params), Some(0), &granted),
                Ok(HostRoute::Forward(HOST_SERVICE_WORKSPACE)),
                "{method}"
            );
        }
        let save = BTreeSet::from(["lithe/host/documents/save".to_string()]);
        assert_eq!(
            host_request(
                "lithe/host/documents/save",
                Some(&json!({ "context": context, "documentID": "d1" })),
                Some(0),
                &save,
            ),
            Ok(HostRoute::Forward("documents"))
        );
        // Every code a host may report keeps a number of its own.
        let host_codes = [
            codes::HOST_UNAVAILABLE,
            codes::HOST_INVALID_PARAMS,
            codes::HOST_CANCELLED,
            codes::HOST_PERMISSION_DENIED,
            codes::HOST_CONTEXT_EXPIRED,
            codes::HOST_AUTHORITY_UNSUPPORTED,
            codes::HOST_VERSION_CONFLICT,
            codes::HOST_LIMIT_EXCEEDED,
            codes::HOST_TIMEOUT,
            codes::HOST_NOT_FOUND,
            codes::HOST_READ_ONLY,
            codes::HOST_UNSUPPORTED_OPTION,
            codes::HOST_PRECONDITION_FAILED,
            codes::HOST_BUSY,
            codes::HOST_RATE_LIMITED,
            codes::HOST_LANGUAGE_SERVER_UNAVAILABLE,
            codes::HOST_LANGUAGE_SERVER_ERROR,
            codes::HOST_METHOD_NOT_DECLARED,
            codes::HOST_TOOL_UNRESOLVED,
            codes::HOST_FOREIGN_CONTRIBUTION,
            codes::HOST_REMOTE_DISCONNECTED,
            codes::HOST_PLATFORM_UNAVAILABLE,
            codes::HOST_ALREADY_EXISTS,
            codes::HOST_DISK_CHANGED,
            codes::HOST_FAILED,
        ];
        for code in host_codes {
            assert_eq!(host_failure(Some(code)).0, code, "{code}");
        }
        let numbers: BTreeSet<i64> = host_codes.iter().map(|code| host_rpc_code(code)).collect();
        assert_eq!(numbers.len(), host_codes.len());
        assert_eq!(host_rpc_code(codes::HOST_ALREADY_EXISTS), -32080);
        assert_eq!(host_rpc_code(codes::HOST_DISK_CHANGED), -32081);
    }

    /// A message over the bound is cut at a character boundary, never inside
    /// a multi-byte character.
    #[test]
    fn long_failure_messages_are_truncated_on_character_boundaries() {
        let message = format!("{}é", "a".repeat(MAX_MESSAGE_BYTES - 1));
        let failure = invocation_outcome(&json!({ "error": { "code": 1, "message": message } }))
            .expect_err("an error response fails");
        assert_eq!(failure.message, "a".repeat(MAX_MESSAGE_BYTES - 1));
    }

    #[test]
    fn only_internal_conversion_accepts_large_snapshots() {
        let response =
            json!({"result": {"files":[{"name":"x.jsonl", "content":"0\n".repeat(1 << 19)}]}});
        assert_eq!(
            invocation_outcome(&response).unwrap_err().code,
            codes::INVALID_RESULT
        );
        assert_eq!(
            conversion_outcome(&response).unwrap()["value"],
            response["result"]
        );
        // The serialized string includes two quotes and one escape per newline.
        let oversized = json!({"result": "\n".repeat(16 << 20)});
        assert_eq!(
            conversion_outcome(&oversized).unwrap_err().code,
            codes::INVALID_RESULT
        );
    }

    #[test]
    fn oversized_results_are_invalid() {
        let result = "x".repeat(MAX_RESULT_BYTES);
        let failure = invocation_outcome(&json!({ "result": result }))
            .expect_err("a result over the bound is refused");
        assert_eq!(failure.code, codes::INVALID_RESULT);
    }

    /// A status message is cut at the progress bound before it reaches the
    /// host, at a character boundary; other methods pass untouched.
    #[test]
    fn forwarded_status_messages_are_bounded() {
        let message = format!("{}é", "a".repeat(MAX_MESSAGE_BYTES - 1));
        let params = json!({ "serverID": "metals", "state": "preparing", "message": message });
        let forwarded = forwarded_host_params(LANGUAGE_SERVER_SET_STATUS, Some(&params));
        assert_eq!(forwarded["message"], "a".repeat(MAX_MESSAGE_BYTES - 1));
        assert_eq!(forwarded["state"], "preparing");
        let request = json!({ "method": "x", "message": "m".repeat(MAX_MESSAGE_BYTES + 1) });
        assert_eq!(
            forwarded_host_params(LANGUAGE_SERVER_REQUEST, Some(&request)),
            request
        );
        assert_eq!(
            forwarded_host_params(LANGUAGE_SERVER_REQUEST, None),
            Value::Null
        );
    }

    /// A content scheme is a lowercase RFC 3986 scheme the host does not own.
    #[test]
    fn content_schemes_exclude_host_owned_ones() {
        for accepted in ["metals-library", "rust-std", "a", "x1+y.z"] {
            assert!(is_content_scheme(accepted), "{accepted}");
        }
        for refused in [
            "", "File", "1abc", "-abc", "a b", "a_b", "file", "https", "data", "lithe", "untitled",
        ] {
            assert!(!is_content_scheme(refused), "{refused}");
        }
        assert!(is_content_scheme(&"a".repeat(64)));
        assert!(!is_content_scheme(&"a".repeat(65)));
    }

    /// Only a session granted the language server methods lists them, and a
    /// session without the grant still lists nothing of the service.
    #[test]
    fn capabilities_list_language_server_methods_only_when_granted() {
        let services = |granted: &[&str]| {
            let granted = granted.iter().map(|method| method.to_string()).collect();
            capabilities_answer(0, &granted)["services"].clone()
        };
        assert!(services(&[]).get(HOST_SERVICE_LANGUAGE_SERVER).is_none());
        let granted = services(&[LANGUAGE_SERVER_REQUEST, LANGUAGE_SERVER_SET_STATUS]);
        let entry = &granted[HOST_SERVICE_LANGUAGE_SERVER];
        assert_eq!(
            entry["methods"],
            json!([LANGUAGE_SERVER_REQUEST, LANGUAGE_SERVER_SET_STATUS])
        );
        assert_eq!(
            entry["notifications"],
            json!([
                LANGUAGE_SERVER_DID_CHANGE_STATE,
                LANGUAGE_SERVER_DID_RECEIVE_NOTIFICATION
            ])
        );
    }

    #[test]
    fn the_registry_is_bounded() {
        let current: BTreeSet<String> = (0..MAX_FUNCTIONS)
            .map(|index| format!("f{index}"))
            .collect();
        let error =
            apply_registration(&current, Some(&json!({ "functions": [{ "id": "extra" }] })))
                .expect_err("the session limit holds");
        assert!(error.contains("Too many"));
    }

    #[test]
    fn search_provider_registration_requires_permission_and_valid_params() {
        let context = json!({ "contextID": "ctx-1", "generation": 1 });
        let valid = json!({
            "context": context,
            "id": "endpoints",
            "title": "Endpoints",
            "function": "search.endpoints",
            "icon": "services",
            "includeInAll": true,
        });
        // Aggregate workspace.metadata grant must not admit workspace.searchProviders.
        let metadata_only: BTreeSet<String> = [HOST_SERVICE_WORKSPACE.to_string()].into();
        let denied = host_request(
            WORKSPACE_REGISTER_SEARCH_PROVIDER,
            Some(&valid),
            Some(0),
            &metadata_only,
        )
        .expect_err("workspace service grant alone must not admit registerSearchProvider");
        assert_eq!(denied.code, codes::HOST_PERMISSION_DENIED);

        let granted: BTreeSet<String> =
            methods_for_permission(PERMISSION_WORKSPACE_SEARCH_PROVIDERS)
                .into_iter()
                .map(str::to_string)
                .collect();
        assert_eq!(
            host_request(
                WORKSPACE_REGISTER_SEARCH_PROVIDER,
                Some(&valid),
                Some(0),
                &granted,
            ),
            Ok(HostRoute::Forward(HOST_SERVICE_WORKSPACE))
        );

        // Optional icon and includeInAll may be omitted.
        let minimal = json!({
            "context": { "contextID": "ctx-1", "generation": 1 },
            "id": "mappers",
            "title": "MyBatis Mappers",
            "function": "search.mappers",
        });
        assert_eq!(
            host_request(
                WORKSPACE_REGISTER_SEARCH_PROVIDER,
                Some(&minimal),
                Some(0),
                &granted,
            ),
            Ok(HostRoute::Forward(HOST_SERVICE_WORKSPACE))
        );

        // Unknown fields return unsupportedOption naming the field.
        let extra = json!({
            "context": { "contextID": "ctx-1", "generation": 1 },
            "id": "endpoints",
            "title": "Endpoints",
            "function": "search.endpoints",
            "priority": 10,
        });
        let unsupported = host_request(
            WORKSPACE_REGISTER_SEARCH_PROVIDER,
            Some(&extra),
            Some(0),
            &granted,
        )
        .expect_err("unknown field must fail with unsupportedOption");
        assert_eq!(unsupported.code, codes::HOST_UNSUPPORTED_OPTION);
        assert_eq!(unsupported.details, Some(json!({ "option": "priority" })));

        // Invalid fields fail with invalidParams.
        for bad in [
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "id": "bad id", "title": "Endpoints", "function": "search.endpoints" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "id": "endpoints", "title": "   ", "function": "search.endpoints" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "id": "endpoints", "title": "a".repeat(MAX_SEARCH_PROVIDER_TITLE_BYTES + 1), "function": "search.endpoints" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "id": "endpoints", "title": "Bad\nTitle", "function": "search.endpoints" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "id": "endpoints", "title": "Endpoints", "function": "bad func" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "id": "endpoints", "title": "Endpoints", "function": "search.endpoints", "icon": "custom.svg" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "id": "endpoints", "title": "Endpoints", "function": "search.endpoints", "includeInAll": "yes" }),
        ] {
            let err = host_request(
                WORKSPACE_REGISTER_SEARCH_PROVIDER,
                Some(&bad),
                Some(0),
                &granted,
            )
            .expect_err("malformed params must be rejected");
            assert_eq!(err.code, codes::HOST_INVALID_PARAMS, "{bad}");
        }
    }

    #[test]
    fn run_ensure_configuration_requires_run_start_and_validates_params() {
        assert!(methods_for_permission("run.start").contains(&RUN_ENSURE_CONFIGURATION));
        let granted: BTreeSet<String> = [RUN_ENSURE_CONFIGURATION.to_string()].into();
        let capabilities = capabilities_answer(0, &granted);
        assert_eq!(
            capabilities["services"][HOST_SERVICE_RUN]["methods"],
            json!([RUN_ENSURE_CONFIGURATION])
        );

        let valid = json!({
            "context": { "contextID": "ctx-1", "generation": 1 },
            "buildSystemID": "@plugin",
            "type": "script",
            "name": "sample",
            "cwd": ".",
            "values": {
                "targetKind": "script",
                "script": "pkg/sample.py",
                "args": ["--verbose"],
                "flag": true,
            },
            "matchFields": ["targetKind", "script"],
            "select": true,
            "start": "run",
        });
        assert_eq!(
            host_request(RUN_ENSURE_CONFIGURATION, Some(&valid), Some(0), &granted),
            Ok(HostRoute::Forward(HOST_SERVICE_RUN))
        );

        // Minimal params: only context and type are required.
        let minimal = json!({
            "context": { "contextID": "ctx-1", "generation": 1 },
            "type": "script",
        });
        assert_eq!(
            host_request(RUN_ENSURE_CONFIGURATION, Some(&minimal), Some(0), &granted),
            Ok(HostRoute::Forward(HOST_SERVICE_RUN))
        );

        // Unknown top-level field returns unsupportedOption naming the field.
        let extra = json!({
            "context": { "contextID": "ctx-1", "generation": 1 },
            "type": "script",
            "scope": "project",
        });
        let unsupported = host_request(RUN_ENSURE_CONFIGURATION, Some(&extra), Some(0), &granted)
            .expect_err("unknown field must fail with unsupportedOption");
        assert_eq!(unsupported.code, codes::HOST_UNSUPPORTED_OPTION);
        assert_eq!(unsupported.details, Some(json!({ "option": "scope" })));

        // Malformed fields fail with invalidParams.
        for bad in [
            json!({ "type": "script" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "bad type" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "buildSystemID": "bad id" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "name": "bad\nname" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "cwd": "a\0b" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "values": [] }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "matchFields": [] }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "matchFields": ["a", "a"] }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "select": "yes" }),
            json!({ "context": { "contextID": "ctx-1", "generation": 1 }, "type": "script", "start": "test" }),
        ] {
            let err = host_request(RUN_ENSURE_CONFIGURATION, Some(&bad), Some(0), &granted)
                .expect_err("malformed params must be rejected");
            assert_eq!(err.code, codes::HOST_INVALID_PARAMS, "{bad}");
        }
    }
}
