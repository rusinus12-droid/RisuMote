//! Core configuration, security, atomic file I/O, `.risup` codec, admin, and journal primitives.

pub mod admin;
pub mod atomic_fs;
pub mod config;
pub mod journal;
pub mod risup;
pub mod security;

pub const RELAY_VERSION: &str = env!("CARGO_PKG_VERSION");
