//! Names of the tool service (plan API-23): where the host finds a tool the
//! plugin requires, for a backend that starts it on its own.

/// Host service of the tool methods. Like `functions`, the grant comes from
/// the manifest, not from a permission: a plugin has it for the tools its
/// `requiresTools` lists, and the host refuses any other tool.
pub const HOST_SERVICE_TOOLS: &str = "tools";

/// Resolves one required tool to the installation the host would run.
pub const TOOLS_RESOLVE: &str = "lithe/host/tools/resolve";
