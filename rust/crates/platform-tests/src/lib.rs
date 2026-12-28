//! Tests that need a real Windows or Unix host.
//!
//! Platform rules that can be written as data live in `lithe-platform` and
//! are unit-tested on every build machine. What only a real operating system
//! can show, such as process trees, `cmd.exe` argument parsing and permission
//! bits, is tested in this package. A build machine for one platform can run
//! `cargo test -p lithe-platform -p lithe-platform-tests` instead of the whole
//! workspace.
//!
//! The tests start only the `lithe-platform-fixture` program that this
//! package builds, never an installed tool. This library holds the protocol
//! the fixture and the tests share.

use std::time::Duration;

/// What the fixture program does, selected by its first argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Writes [`READY_PREFIX`] and its process ID as one line, then runs
    /// until its standard input closes, like a language server.
    Hold,
    /// Starts a [`Mode::Hold`] child that shares its standard streams, then
    /// waits for it: a two-level tree like `cmd.exe` starting `java`. The
    /// ready line therefore comes from the child, and the output stream
    /// closes only once both processes have exited.
    Parent,
    /// Writes [`FAILURE_OUTPUT`] and [`FAILURE_ERROR`] to its standard
    /// streams and exits with [`FAILURE_EXIT_CODE`].
    Failure,
    /// Writes [`STREAM_LINE`] lines until writing fails or
    /// [`STREAM_DURATION`] passes.
    Stream,
    /// Like [`Mode::Parent`], but the child is a [`Mode::Linger`] in a
    /// process group of its own, as a plugin backend starts a program it may
    /// stop alone. The child ends only when it is ended.
    Regroup,
    /// Writes its remaining arguments, one per line, to the file named by
    /// [`ECHO_FILE_ENV`], exactly as the platform passed them.
    EchoArguments,
    /// Runs the Git AskPass helper for the prompt in its next argument, as
    /// Git or SSH would, and exits with the helper's exit code.
    AskPass,
    /// Speaks MCP on its standard streams, one JSON text per line, as the
    /// [`McpBehavior`] its next argument names says.
    McpServer,
    /// Writes [`READY_PREFIX`] and its process ID as one line, then runs
    /// until [`LIFETIME_LIMIT`] whatever happens to its streams: a process
    /// that only ends when it is ended.
    Linger,
    /// Writes [`QUICK_OUTPUT`] to standard output and exits with status 0.
    QuickExit,
    /// Writes deterministic bytes to standard output and standard error, sized
    /// by its two integer arguments (`<stdout_bytes> <stderr_bytes>`), then exits 0.
    Burst,
    /// Writes sorted `KEY=VALUE` lines of its process environment to standard output.
    EchoEnv,
    /// Copies standard input to standard output until EOF and exits with status 0.
    EchoInput,
    /// Starts a [`Mode::Linger`] child that shares its standard streams and
    /// exits with status 0 without waiting for it: a helper that outlives Git
    /// and still holds its output pipes.
    Abandon,
    /// Writes [`QUICK_OUTPUT`] and then as many `O` bytes as its second
    /// argument says to standard output, copies its standard output and error
    /// handles into the running process whose ID is its first argument, and
    /// exits with status 0. On Windows this is what a process outside the tree
    /// that inherited the output pipes looks like; elsewhere it fails.
    HandOff,
}

/// How a [`Mode::McpServer`] fixture behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpBehavior {
    /// Answers `initialize` and lists [`MCP_TOOL`], after writing the value
    /// of [`MCP_SECRET_ENV`] to its standard error.
    Serve,
    /// Starts a [`Mode::Linger`] child first, then serves; its `serverInfo`
    /// names itself and the child as [`process_mark`]s.
    Tree,
    /// As [`McpBehavior::Tree`], but never answers `tools/list`.
    TreeSilent,
    /// Exits with [`MCP_EXIT_CODE`] when asked to `initialize`.
    Exit,
}

impl McpBehavior {
    /// Every behavior, in declaration order.
    pub const ALL: [Self; 4] = [Self::Serve, Self::Tree, Self::TreeSilent, Self::Exit];

    /// The argument that selects this behavior.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Serve => "serve",
            Self::Tree => "tree",
            Self::TreeSilent => "tree-silent",
            Self::Exit => "exit",
        }
    }

    /// The behavior that `name` selects.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|behavior| behavior.name() == name)
    }
}

/// The tool a [`Mode::McpServer`] fixture lists.
pub const MCP_TOOL: &str = "echo";

/// Environment variable whose value a [`McpBehavior::Serve`] fixture writes
/// to its standard error.
pub const MCP_SECRET_ENV: &str = "LITHE_PLATFORM_FIXTURE_MCP_SECRET";

/// Exit code of a [`McpBehavior::Exit`] fixture.
pub const MCP_EXIT_CODE: i32 = 5;

/// A process ID and the key of its start, as `<id>:<key>`.
pub fn process_mark(process_id: u32, start_key: u64) -> String {
    format!("{process_id}:{start_key}")
}

/// The process ID and start key of a [`process_mark`].
pub fn parse_process_mark(mark: &str) -> Option<(u32, u64)> {
    let (process_id, start_key) = mark.split_once(':')?;
    Some((process_id.parse().ok()?, start_key.parse().ok()?))
}

impl Mode {
    /// Every mode, in declaration order.
    pub const ALL: [Self; 15] = [
        Self::Hold,
        Self::Parent,
        Self::Failure,
        Self::Stream,
        Self::Regroup,
        Self::EchoArguments,
        Self::AskPass,
        Self::McpServer,
        Self::Linger,
        Self::QuickExit,
        Self::Burst,
        Self::EchoEnv,
        Self::EchoInput,
        Self::Abandon,
        Self::HandOff,
    ];

    /// The argument that selects this mode.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Parent => "parent",
            Self::Failure => "failure",
            Self::Stream => "stream",
            Self::Regroup => "regroup",
            Self::EchoArguments => "echo-arguments",
            Self::AskPass => "askpass",
            Self::McpServer => "mcp-server",
            Self::Linger => "linger",
            Self::QuickExit => "quick-exit",
            Self::Burst => "burst",
            Self::EchoEnv => "echo-env",
            Self::EchoInput => "echo-input",
            Self::Abandon => "abandon",
            Self::HandOff => "hand-off",
        }
    }

    /// The mode that `name` selects.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }
}

/// Starts the line a [`Mode::Hold`] fixture writes once it runs.
pub const READY_PREFIX: &str = "ready ";

/// Standard output of a [`Mode::QuickExit`] fixture.
pub const QUICK_OUTPUT: &str = "fixture-quick-ok\n";

/// Standard output of a [`Mode::Failure`] fixture.
pub const FAILURE_OUTPUT: &str = "fixture output";

/// Standard error of a [`Mode::Failure`] fixture.
pub const FAILURE_ERROR: &str = "fixture error";

/// Exit code of a [`Mode::Failure`] fixture.
pub const FAILURE_EXIT_CODE: i32 = 23;

/// The line a [`Mode::Stream`] fixture repeats.
pub const STREAM_LINE: &str = "fixture-ready";

/// How long a [`Mode::Stream`] fixture writes when nobody stops it.
pub const STREAM_DURATION: Duration = Duration::from_secs(3);

/// Environment variable that names the file a [`Mode::EchoArguments`]
/// fixture writes.
pub const ECHO_FILE_ENV: &str = "LITHE_PLATFORM_FIXTURE_ECHO_FILE";

/// Longest time any fixture runs. A test that fails to end its fixture
/// therefore leaves no process behind for longer than this.
pub const LIFETIME_LIMIT: Duration = Duration::from_secs(30);

/// Exit code of a fixture that reached [`LIFETIME_LIMIT`].
pub const LIFETIME_EXIT_CODE: i32 = 124;

/// Parses the process ID from a line that a [`Mode::Hold`] fixture wrote.
pub fn ready_process_id(line: &str) -> Option<u32> {
    line.trim_end().strip_prefix(READY_PREFIX)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{
        parse_process_mark, process_mark, ready_process_id, McpBehavior, Mode, READY_PREFIX,
    };

    #[test]
    fn every_mode_is_selected_by_its_own_name() {
        for mode in Mode::ALL {
            assert_eq!(Mode::from_name(mode.name()), Some(mode));
        }
        assert_eq!(Mode::from_name("unknown"), None);
        for behavior in McpBehavior::ALL {
            assert_eq!(McpBehavior::from_name(behavior.name()), Some(behavior));
        }
        assert_eq!(McpBehavior::from_name("unknown"), None);
    }

    #[test]
    fn process_marks_carry_the_id_and_the_start() {
        assert_eq!(parse_process_mark(&process_mark(42, 7)), Some((42, 7)));
        assert_eq!(parse_process_mark("42"), None);
        assert_eq!(parse_process_mark("a:7"), None);
    }

    #[test]
    fn ready_lines_carry_the_process_id() {
        assert_eq!(ready_process_id(&format!("{READY_PREFIX}42\r\n")), Some(42));
        assert_eq!(ready_process_id("ready"), None);
        assert_eq!(ready_process_id("other 42"), None);
    }
}
