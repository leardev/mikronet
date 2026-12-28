//! MikroNet backend — Rust port of the .NET MikrotikNetwork.Api.

pub mod api;
pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod format;
pub mod hub;
pub mod ids;
pub mod json;
pub mod migrations_list;
pub mod models;
pub mod polling;
pub mod server;
pub mod services;
pub mod state;
pub mod state_ext;
pub mod version;

// Only the benchmark uses it; this tells cargo's unused-dependency lint so
#[cfg(feature = "bench")]
use criterion as _;
