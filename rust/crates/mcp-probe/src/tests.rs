//! Unit tests: the handshake over an in-memory channel, the command rules
//! for each platform, the standard-error summary, `stdio` checks against
//! the scripted server, and `http`/`sse` checks against servers on a
//! loopback port of this test.

mod command;
mod running;
mod session;
mod stderr;
mod stdio;
mod web;
