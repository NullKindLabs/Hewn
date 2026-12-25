//! Afterquill local runtime. Provides the download service (the only network-capable module), local
//! model store, worker supervision and settings persistence. No module in this crate exposes a
//! way for inference workers to reach the network or for download requests to carry user data.

pub mod catalog;
pub mod dictation;
pub mod download;
pub mod gguf;
pub mod latency;
pub mod models;
pub mod paths;
pub mod speech_helper;
pub mod speech_windows;
pub mod store;
pub mod temp;
#[cfg(target_os = "windows")]
pub mod windows_sandbox;
#[cfg(all(not(target_os = "windows"), test))]
mod windows_sandbox;
pub mod workers;
