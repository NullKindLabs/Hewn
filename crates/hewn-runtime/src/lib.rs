//! Afterquill local runtime. Provides the download service (the only network-capable module), local
//! model store, worker supervision and settings persistence. No module in this crate exposes a
//! way for inference workers to reach the network or for download requests to carry user data.

pub mod catalog;
pub mod download;
pub mod gguf;
pub mod models;
pub mod paths;
pub mod speech_helper;
pub mod store;
pub mod temp;
pub mod workers;
