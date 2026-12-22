pub mod auth;
pub mod billing;
pub mod bucket;
mod confirm;
mod connection;
pub mod context;
pub mod database;
pub mod deploy;
pub mod deployments;
pub mod disk;
pub mod email;
pub mod env;
pub mod link;
pub mod logs;
pub mod metrics;
mod new_file;
pub mod project;
pub mod service;
pub mod shell;
pub mod status;

use anyhow::{anyhow, Result};

/// Splits `KEY=VALUE` at the first `=`, so the value may contain `=` itself.
pub fn parse_key_value(raw: &str) -> Result<(&str, &str)> {
    raw.split_once('=')
        .ok_or_else(|| anyhow!("invalid '{}', expected KEY=VALUE", raw))
}
