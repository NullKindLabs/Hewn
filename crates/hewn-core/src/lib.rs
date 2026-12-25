//! Afterquill core: deterministic, network-free logic shared by the desktop app, CLI and tests.
//!
//! Nothing in this crate can open a socket. Inference workers, downloads and audio capture live
//! in `hewn-runtime` / the shell so that rendering and rewrite validation stay independent of
//! UI, microphone, network and language models.

pub mod diff;
pub mod gesture;
pub mod glossary;
pub mod insertion;
pub mod lang;
pub mod packs;
pub mod prefs;
pub mod protect;
pub mod render;
pub mod rewrite;
pub mod translate;
pub mod translit;

pub const APP_NAME: &str = "Afterquill";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use lang::{OutputMode, ScriptPreference, SpokenLanguage};
pub use translit::IndicScript;
pub use prefs::{
    resolve_preferences, AppOverride, GlobalPreferences, PreferenceOverride, ResolvedPreferences,
    CURRENT_PREFS_SCHEMA,
};
pub use render::{
    render_transcript, PackVersions, RecognitionMetadata, RenderError, RenderErrorCode,
    RenderInput, RenderMapping, RenderResult, RenderStatus, RenderWarning, RenderWarningCode,
    HI_RENDERER_VERSION, KN_RENDERER_VERSION,
};
