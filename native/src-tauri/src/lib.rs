//! Shared core Rust engine for `ru-skydive` (GUI desktop agent) and `ru-skydive-mcp` (native MCP stdio server).

pub mod config;
pub mod cua_sidecar;
pub mod excel_turbo;
pub mod mcp_server;
pub mod oauth;
pub mod ocr_local;
pub mod privacy;
pub mod report_engine;
pub mod router;
pub mod stt_local;
pub mod updater;
pub mod voice;
pub mod win_native;
pub mod workflows;
