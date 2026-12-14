use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::PlatformResult;

/// The 5 fixed host automation scripts from Contract 2.17.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostScriptKind {
    ShowNotification,
    SetVolume,
    CreateNote,
    TodaysEvents,
    OpenHttpsLink,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostScriptRequest {
    pub kind: HostScriptKind,
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostScriptOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub result: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaWorkerRequest {
    InspectImage { path: PathBuf, max_megapixels: u32 },
    ExtractVideoFrames { path: PathBuf, max_dim: u32 },
    OcrImage { path: PathBuf },
    DetectBarcodes { path: PathBuf },
    DominantColors { path: PathBuf, count: u8 },
    DetectLanguage { text: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MediaWorkerResponse {
    ImageBrief {
        width: u32,
        height: u32,
        caption_or_summary: String,
    },
    VideoBrief {
        duration_ms: u64,
        frame_count: u32,
        summary: String,
    },
    OcrResult {
        text: String,
    },
    BarcodeResult {
        payloads: Vec<String>,
    },
    DominantColors {
        hex_colors: Vec<String>,
    },
    LanguageDetect {
        language: Option<String>,
        confidence: f32,
    },
}

/// Contract 2.17: Host Automation Scripts & Out-of-Process Media/AI Worker.
#[async_trait]
pub trait HostScriptsAndLocalMedia: Send + Sync {
    async fn execute_host_script(
        &self,
        req: HostScriptRequest,
        timeout_secs: u64,
    ) -> PlatformResult<HostScriptOutput>;

    async fn invoke_media_worker(
        &self,
        req: MediaWorkerRequest,
    ) -> PlatformResult<MediaWorkerResponse>;
}

/// Optional Platform Adapter: OS-Native Notes store (returns `UnsupportedOnPlatform` when absent).
#[async_trait]
pub trait NotesAdapter: Send + Sync {
    async fn list_notes(&self, limit: usize) -> PlatformResult<Vec<serde_json::Value>>;
    async fn create_note(&self, title: &str, body: &str) -> PlatformResult<String>;
}

/// Optional Platform Adapter: OS-Native Reminders store (returns `UnsupportedOnPlatform` when absent).
#[async_trait]
pub trait RemindersAdapter: Send + Sync {
    async fn list_reminders(
        &self,
        include_completed: bool,
    ) -> PlatformResult<Vec<serde_json::Value>>;
    async fn create_reminder(&self, title: &str, due_iso: Option<&str>) -> PlatformResult<String>;
}

/// Optional Platform Adapter: Native Host IDE Workspace MCP bridge.
#[async_trait]
pub trait HostIdeBridge: Send + Sync {
    async fn ide_name(&self) -> PlatformResult<String>;
    async fn call_workspace_tool(
        &self,
        tool: &str,
        args: serde_json::Value,
    ) -> PlatformResult<serde_json::Value>;
}

/// Optional Platform Adapter: External Visual Companion SHM frame bridge.
#[async_trait]
pub trait VisualCompanionShm: Send + Sync {
    async fn publish_status_frame(&self, state_json: &serde_json::Value) -> PlatformResult<()>;
}
