//! `skiffd` keeps sessions alive across client restarts. Clients (the desktop
//! app, later a TUI or a remote client) speak the protocol in `skiff_core`.

mod command;
pub mod events;
pub mod identity;
mod log_text;
pub mod paths;
pub mod program_status;
pub mod pty;
pub mod schedule;
pub mod screen;
pub mod server;
pub mod session;
pub mod session_log;
pub mod shellenv;
pub mod stop;
pub mod watcher;
pub mod workspace;
