//! Platform-independent Core Harness Engine (`dictator-liberated-core`).
//!
//! Houses configuration & two-root persistence, cryptographic pairing & meet-semilattice
//! policy sealing, journal/incidents/diagnostics, 7-phase VM lifecycle,
//! golden layer acquisition, atomic storage migration, encrypted transfer channel,
//! agent/app self-updates, host HTTP/vsock proxy, LLM normalization, local health,
//! OAuth/CLI auth, 3-stage SSRF guard, and evaluation runner.

pub mod agent_desktop;
pub mod agent_link;
pub mod agent_update;
pub mod agents;
pub mod anthropic_bridge;
pub mod app_update;
pub mod automations;
pub mod claude_code;
pub mod cli_auth;
pub mod config;
pub mod deep_memory;
pub mod diagnostics;
pub mod dictation;
pub mod embeddings_cache;
pub mod error;
pub mod eval;
pub mod fast_path;
pub mod goals;
pub mod golden;
pub mod grammers_bridge;
pub mod groups;
pub mod host_scripts;
pub mod incidents;
pub mod injection_guard;
pub mod ipc_server;
pub mod journal;
pub mod llm;
pub mod local_model_health;
pub mod loopback_completion;
pub mod loops;
pub mod mcp_client;
pub mod mcp_oauth;
pub mod media_worker;
pub mod memory;
pub mod missions;
pub mod oauth;
pub mod pending_recovery;
pub mod permissions_v2;
pub mod persistence;
pub mod pim;
pub mod plugins;
pub mod proxy;
pub mod replay_buffer;
pub mod report_review;
pub mod runtime_deps;
pub mod sealing;
pub mod slash_commands;
pub mod sources_manifest;
pub mod ssrf;
pub mod storage_migration;
pub mod strict_json;
pub mod tasks;
pub mod timers;
pub mod tool_catalog;
pub mod tool_learning;
pub mod tool_router;
pub mod tool_shortcuts;
pub mod transfer_channel;
pub mod turn_queue;
pub mod usage_log;
pub mod vm;

use std::sync::Arc;

use dictator_liberated_platform_common::PlatformServices;
use dictator_liberated_telegram::TelegramTransport;

pub use error::{CoreError, CoreResult};

/// Top-level handle binding platform services and the active Telegram transport.
pub struct CoreHarnessContext {
    pub platform: Arc<dyn PlatformServices>,
    pub telegram: Arc<dyn TelegramTransport>,
}

impl CoreHarnessContext {
    #[must_use]
    pub fn new(platform: Arc<dyn PlatformServices>, telegram: Arc<dyn TelegramTransport>) -> Self {
        Self { platform, telegram }
    }
}
