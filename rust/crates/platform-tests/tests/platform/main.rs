//! Tests that need a real Windows or Unix host.
//!
//! Every module shares one test binary, so the helpers in `support` and the
//! dependencies are built once.

mod askpass;
mod entries;
mod git_executable;
mod lsp_process;
mod mcp;
mod paths;
mod permissions;
mod process_tree;
mod rename_rollback;
mod scoped_read;
mod socket;
mod support;
