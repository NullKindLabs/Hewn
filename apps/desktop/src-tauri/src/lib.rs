//! Afterquill desktop shell (macOS preview). The Tauri layer wires typed local commands to the
//! offline renderer, local model store, worker processes and the macOS platform adapter.

mod capture;

#[cfg(target_os = "macos")]
mod macos;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use capture::{write_wav_16k, RecordingController};
use hewn_core::diff::{assemble_rewrite, validate_rewrite, RewriteReview};
use hewn_core::glossary::Glossary;
use hewn_core::insertion::{
    confirmed_paste_clipboard_flags, expected_text_after_paste, plan_insertion, try_claim_delivery,
    unconfirmed_paste_clipboard_flags, FallbackReason, FocusChange, InsertionContext, InsertionPlan,
};
use hewn_core::lang::{restore_telugu_script, ScriptPreference, SpokenLanguage};
use hewn_core::packs::{ModelEntry, ModelKind, VerifiedCatalog};
use hewn_core::prefs::{
    resolve_preferences, AppOverride, AppOverrideMap, AppSettings, GlobalPreferences,
    PreferenceOverride, ResolvedPreferences, ThemePreference,
};
use hewn_core::render::{
    render_transcript, speech_quality_warnings, PackVersions, RecognitionMetadata, RenderInput, RenderResult, RenderStatus, SpeechPath,
};
use hewn_core::rewrite::{build_rewrite_prompt, REWRITE_DEADLINE_MS};
use hewn_runtime::catalog::embedded_catalog;
use hewn_runtime::download::{
    fetch_catalog_model, DownloadProgress, DownloadService, DownloadState,
};
use hewn_runtime::models::{
    active_model_for, check_entry_compatibility, import_model, is_large_speech_model, list_installed,
    load_installed, remove_model, rollback_model, speech_model_for, verify_model, InstalledModel,
};
use hewn_runtime::paths::HewnPaths;
use hewn_runtime::store::{
    self, delete_history, load_app_settings, load_glossary, load_history, load_overrides,
    load_preferences, now_unix, save_app_settings, save_glossary, save_history, save_overrides,
    save_preferences, set_app_override, HistoryEntry,
};
use hewn_runtime::temp::{cleanup_stale_files, TempGuard};
use hewn_runtime::workers::{
    desktop_worker_status, discover_desktop_llama, discover_desktop_worker, rewrite_with_llama,
    transcribe_wav, WorkerError, WorkerStatus, WHISPER_BIN,
};
use serde::{Deserialize, Serialize};
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_global_shortcut::Modifiers;

#[cfg(target_os = "macos")]
use macos::CapturedTarget;

const EVENT_SESSION: &str = "hewn://session";
const EVENT_DOWNLOAD: &str = "hewn://download";
#[cfg(target_os = "macos")]
const MAIN_SHORTCUT_DISPLAY: &str = "⌥ Option";
#[cfg(target_os = "macos")]
const MAIN_SHORTCUT_ACCELERATOR: &str = "Option";
#[cfg(not(target_os = "macos"))]
const MAIN_SHORTCUT_DISPLAY: &str = "Ctrl+Shift+Space";
#[cfg(not(target_os = "macos"))]
const MAIN_SHORTCUT_ACCELERATOR: &str = "Control+Shift+Space";

// ---------------------------------------------------------------------------------------------
// Serializable view types (camelCase for the TypeScript frontend)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionStage {
    Recording,
    Transcribing,
    Rendering,
    Inserting,
    Review,
    Ready,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionSource {
    Microphone,
    Typed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RewriteState {
    Idle,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerMode {
    Hold,
    Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NextAction {
    OpenSetup,
    OpenModels,
    OpenMicSettings,
    OpenAccessibility,
    RetryDictation,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionErrorInfo {
    pub code: String,
    pub message: String,
    pub next_action: NextAction,
    pub retryable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiptMode {
    DirectPaste,
    ClipboardCopy,
    ManualOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsertionReceipt {
    pub mode: ReceiptMode,
    pub pasted: bool,
    pub copied_to_clipboard: bool,
    pub clipboard_restored: Option<bool>,
    pub manual_paste_required: bool,
    pub reason: Option<FallbackReason>,
    pub headline: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionTimings {
    pub capture_ms: Option<u64>,
    pub asr_ms: Option<u64>,
    pub render_ms: Option<u64>,
    pub rewrite_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: String,
    pub generation: u64,
    pub stage: SessionStage,
    pub source: SessionSource,
    pub app_id: Option<String>,
    pub app_name: Option<String>,
    pub target_captured: bool,
    pub preferences: Option<ResolvedPreferences>,
    pub original_asr: Option<String>,
    pub render: Option<RenderResult>,
    pub rewrite: Option<RewriteReview>,
    pub rewrite_job_id: Option<String>,
    pub rewrite_state: RewriteState,
    pub rewrite_error: Option<String>,
    pub error: Option<SessionErrorInfo>,
    pub insertion: Option<InsertionReceipt>,
    pub timings: SessionTimings,
    pub committed: bool,
    pub created_at_unix: u64,
    #[serde(default)]
    pub trigger_mode: Option<TriggerMode>,
    /// Language label reported by the local recognizer for this session, when available.
    #[serde(default)]
    pub detected_language: Option<String>,
    /// True when Auto detection ran for this session but produced no usable language label.
    #[serde(default)]
    pub detection_unknown: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLevel {
    pub level: f32,
    pub elapsed_ms: u64,
    pub recording: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionStatus {
    pub microphone: String,
    pub microphone_authorized: bool,
    pub accessibility_trusted: bool,
    pub direct_paste_supported: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutInfo {
    pub accelerator: String,
    pub display: String,
    pub hold_to_talk: bool,
    pub cancel_key: String,
    pub registered: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsView {
    pub catalog: Option<VerifiedCatalog>,
    pub catalog_error: Option<String>,
    pub installed: Vec<InstalledModel>,
    /// Installed models that have a retained previous working version available for rollback.
    pub previous_model_ids: Vec<String>,
    pub workers: WorkerStatus,
    pub data_root: String,
    pub app_version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub bundle_id: String,
    pub data_root: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub app: AppInfo,
    pub preferences: GlobalPreferences,
    pub overrides: Vec<AppOverride>,
    pub settings: AppSettings,
    pub glossary: Glossary,
    pub permissions: PermissionStatus,
    pub models: ModelsView,
    pub shortcut: ShortcutInfo,
    pub history: Vec<HistoryEntry>,
    pub download: Option<DownloadView>,
    pub session: Option<SessionView>,
    pub events: EventNames,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventNames {
    pub session: String,
    pub download: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadPhase {
    Starting,
    Downloading,
    Verifying,
    Installed,
    Failed,
    Cancelled,
}

impl DownloadPhase {
    pub fn is_final(self) -> bool {
        matches!(self, DownloadPhase::Installed | DownloadPhase::Failed | DownloadPhase::Cancelled)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadView {
    pub job_id: String,
    pub model_id: String,
    pub phase: DownloadPhase,
    pub file_name: String,
    pub file_index: usize,
    pub file_count: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub overall_done: u64,
    pub overall_total: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    #[serde(default)]
    pub theme: Option<ThemePreference>,
    #[serde(default)]
    pub onboarding_complete: Option<bool>,
    #[serde(default)]
    pub rewrite_enabled: Option<bool>,
    #[serde(default)]
    pub save_history: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RenderOverrides {
    pub spoken_language: Option<SpokenLanguage>,
    pub hi_script: Option<ScriptPreference>,
    pub kn_script: Option<ScriptPreference>,
    pub app_id: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Internal state
// ---------------------------------------------------------------------------------------------

struct ActiveSession {
    view: SessionView,
    #[cfg(target_os = "macos")]
    target: Option<CapturedTarget>,
    mode: TriggerMode,
    cancel: Arc<AtomicBool>,
    rewrite_cancel: Option<Arc<AtomicBool>>,
    /// Claimed atomically before any delivery dispatch (auto-insert or explicit Insert). Once
    /// true it is never cleared, so a session cannot paste/copy twice even on uncertain outcome
    /// or concurrent requests.
    delivery_claimed: bool,
}

struct Inner {
    prefs: GlobalPreferences,
    overrides: AppOverrideMap,
    settings: AppSettings,
    glossary: Glossary,
    session: Option<ActiveSession>,
    download: Option<DownloadView>,
    download_cancel: Option<Arc<AtomicBool>>,
    history: Vec<HistoryEntry>,
}

struct AppState {
    paths: HewnPaths,
    inner: Mutex<Inner>,
    recording: RecordingController,
    generation: AtomicU64,
    job_counter: AtomicU64,
    hotkey_down: AtomicBool,
    shortcut_registered: AtomicBool,
    /// Deferred reconciliation of the temporary global Esc cancel shortcut. Callers only bump
    /// the request sequence; the main-thread pass derives whether Esc should be registered from
    /// the current session stage/cancel state. Never performed while holding the session mutex.
    escape_request_seq: AtomicU64,
    escape_applied_seq: AtomicU64,
    escape_applied: AtomicBool,
}

impl AppState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn emit_session(app: &AppHandle, view: &SessionView) {
    let _ = app.emit(EVENT_SESSION, view);
}

fn emit_download(app: &AppHandle, view: &DownloadView) {
    let _ = app.emit(EVENT_DOWNLOAD, view);
}

fn current_view(state: &AppState) -> Option<SessionView> {
    state.lock().session.as_ref().map(|s| s.view.clone())
}

// ---------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn permission_status() -> PermissionStatus {
    let mic = macos::microphone_status();
    PermissionStatus {
        microphone: mic.as_str().to_string(),
        microphone_authorized: mic == macos::MicStatus::Authorized,
        accessibility_trusted: macos::accessibility_trusted(false),
        direct_paste_supported: true,
    }
}

#[cfg(not(target_os = "macos"))]
fn permission_status() -> PermissionStatus {
    PermissionStatus {
        microphone: "unavailable".into(),
        microphone_authorized: false,
        accessibility_trusted: false,
        direct_paste_supported: false,
    }
}

#[tauri::command]
fn refresh_permissions() -> PermissionStatus {
    permission_status()
}

#[tauri::command]
fn request_accessibility() -> PermissionStatus {
    #[cfg(target_os = "macos")]
    {
        let _ = macos::accessibility_trusted(true);
    }
    permission_status()
}

#[tauri::command]
fn open_privacy_pane(pane: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::open_privacy_pane(&pane)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pane;
        Err("Privacy panes are only implemented in the macOS preview".into())
    }
}

/// Ask macOS for microphone access by starting a very short local input stream. The OS shows its
/// standard permission prompt when status is undetermined; the UI polls `refresh_permissions`.
#[tauri::command]
async fn request_microphone(state: State<'_, Arc<AppState>>) -> Result<PermissionStatus, String> {
    let s = state.inner().clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if s.recording.start().is_ok() {
            std::thread::sleep(Duration::from_millis(450));
            s.recording.cancel();
        }
    })
    .await;
    Ok(permission_status())
}

#[tauri::command]
fn open_privacy_for_app(pane: String) -> Result<(), String> {
    open_privacy_pane(pane)
}

// ---------------------------------------------------------------------------------------------
// Preferences / settings / glossary / history
// ---------------------------------------------------------------------------------------------

fn overrides_vec(map: &AppOverrideMap) -> Vec<AppOverride> {
    map.values().cloned().collect()
}

fn merge_stored_global_output_mode(
    mut prefs: GlobalPreferences,
    stored: Option<&GlobalPreferences>,
) -> GlobalPreferences {
    if prefs.output_mode.is_none() {
        if let Some(mode) = stored.and_then(|s| s.output_mode) {
            prefs.output_mode = Some(mode);
        }
    }
    prefs
}

fn merge_stored_override_output_mode(
    mut values: PreferenceOverride,
    existing: Option<&AppOverride>,
) -> PreferenceOverride {
    if values.output_mode.is_none() {
        if let Some(mode) = existing.and_then(|o| o.values.output_mode) {
            values.output_mode = Some(mode);
        }
    }
    values
}

#[tauri::command]
fn set_preferences(state: State<'_, Arc<AppState>>, preferences: GlobalPreferences) -> Result<GlobalPreferences, String> {
    if preferences.schema_version != hewn_core::prefs::CURRENT_PREFS_SCHEMA {
        // Normalize from the UI; persisted format is always the current schema.
    }
    let mut prefs = preferences;
    prefs.schema_version = hewn_core::prefs::CURRENT_PREFS_SCHEMA;
    // Legacy UI payloads do not include outputMode. Never silently erase an explicit mode
    // saved by the native macOS app; only an explicit outputMode value changes it.
    let stored = load_preferences(&state.paths).ok();
    prefs = merge_stored_global_output_mode(prefs, stored.as_ref());
    save_preferences(&state.paths, &prefs).map_err(|e| e.to_string())?;
    state.lock().prefs = prefs.clone();
    Ok(prefs)
}

#[tauri::command]
fn set_app_override_cmd(
    state: State<'_, Arc<AppState>>,
    app_id: String,
    app_name: Option<String>,
    values: PreferenceOverride,
) -> Result<Vec<AppOverride>, String> {
    // Preserve an explicit per-app outputMode saved by the native macOS app when the legacy
    // UI sends only spokenLanguage / script fields. Reset still removes the whole record.
    let existing = load_overrides(&state.paths).ok();
    let values = merge_stored_override_output_mode(
        values,
        existing.as_ref().and_then(|map| map.get(app_id.trim())),
    );
    let map = set_app_override(&state.paths, &app_id, app_name, values).map_err(|e| e.to_string())?;
    state.lock().overrides = map.clone();
    Ok(overrides_vec(&map))
}

#[tauri::command]
fn reset_app_override_cmd(state: State<'_, Arc<AppState>>, app_id: String) -> Result<Vec<AppOverride>, String> {
    let mut map = load_overrides(&state.paths).map_err(|e| e.to_string())?;
    map.remove(app_id.trim());
    save_overrides(&state.paths, &map).map_err(|e| e.to_string())?;
    state.lock().overrides = map.clone();
    Ok(overrides_vec(&map))
}

fn rewrite_ready(state: &AppState) -> Option<InstalledModel> {
    active_model_for(&state.paths, ModelKind::Rewrite).filter(|m| model_files_ok(state, m))
}

fn speech_ready(state: &AppState, language: SpokenLanguage) -> Option<InstalledModel> {
    speech_model_for(&state.paths, language).filter(|m| model_files_ok(state, m))
}

fn model_files_ok(state: &AppState, model: &InstalledModel) -> bool {
    !model.files.is_empty()
        && model.files.iter().all(|f| {
            std::fs::metadata(state.paths.blob_path(&f.blob_sha256))
                .map(|m| m.len() == f.size_bytes)
                .unwrap_or(false)
        })
}

#[tauri::command]
fn update_app_settings(state: State<'_, Arc<AppState>>, patch: SettingsPatch) -> Result<AppSettings, String> {
    if patch.rewrite_enabled == Some(true) {
        if rewrite_ready(&state).is_none() {
            return Err("Download a local rewrite model before turning on rewrite previews.".into());
        }
        if discover_desktop_llama().is_none() {
            return Err("The local llama.cpp completion worker is not available, so rewrite previews stay off. Dictation-only still works.".into());
        }
    }
    let mut inner = state.lock();
    let mut settings = inner.settings.clone();
    if let Some(theme) = patch.theme {
        settings.theme = theme;
    }
    if let Some(v) = patch.onboarding_complete {
        settings.onboarding_complete = v;
    }
    if let Some(v) = patch.rewrite_enabled {
        settings.rewrite_enabled = v;
    }
    if let Some(v) = patch.save_history {
        settings.save_history = v;
    }
    save_app_settings(&state.paths, &settings).map_err(|e| e.to_string())?;
    inner.settings = settings.clone();
    if patch.save_history == Some(false) {
        // Turning off history removes retained entries immediately.
        let _ = delete_history(&state.paths);
        inner.history.clear();
    } else if patch.save_history == Some(true) && inner.history.is_empty() {
        inner.history = load_history(&state.paths, true).map_err(|e| e.to_string())?;
    }
    Ok(settings)
}

#[tauri::command]
fn list_history(state: State<'_, Arc<AppState>>) -> Vec<HistoryEntry> {
    let inner = state.lock();
    if inner.settings.save_history {
        inner.history.clone()
    } else {
        Vec::new()
    }
}

#[tauri::command]
fn clear_history(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let mut inner = state.lock();
    inner.history.clear();
    delete_history(&state.paths).map_err(|e| e.to_string())
}

#[tauri::command]
fn add_glossary_term(state: State<'_, Arc<AppState>>, term: String, note: Option<String>) -> Result<Glossary, String> {
    let mut inner = state.lock();
    let mut glossary = inner.glossary.clone();
    glossary.add(&term, note).map_err(|e| e.to_string())?;
    save_glossary(&state.paths, &glossary).map_err(|e| e.to_string())?;
    inner.glossary = glossary.clone();
    Ok(glossary)
}

#[tauri::command]
fn remove_glossary_term(state: State<'_, Arc<AppState>>, term: String) -> Result<Glossary, String> {
    let mut inner = state.lock();
    let mut glossary = inner.glossary.clone();
    glossary.remove(&term).map_err(|e| e.to_string())?;
    save_glossary(&state.paths, &glossary).map_err(|e| e.to_string())?;
    inner.glossary = glossary.clone();
    Ok(glossary)
}

#[tauri::command]
fn import_glossary(state: State<'_, Arc<AppState>>, json: String) -> Result<Glossary, String> {
    let glossary = Glossary::from_json_str(&json).map_err(|e| e.to_string())?;
    save_glossary(&state.paths, &glossary).map_err(|e| e.to_string())?;
    state.lock().glossary = glossary.clone();
    Ok(glossary)
}

#[tauri::command]
fn export_glossary(state: State<'_, Arc<AppState>>) -> String {
    state.lock().glossary.to_json_string()
}

// ---------------------------------------------------------------------------------------------
// Models and catalog
// ---------------------------------------------------------------------------------------------

fn models_view(state: &AppState) -> ModelsView {
    let (catalog, catalog_error) = match embedded_catalog() {
        Ok(c) => (Some(c), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let installed = list_installed(&state.paths);
    let previous_model_ids = installed
        .iter()
        .filter(|m| {
            state
                .paths
                .previous_record_path(&m.id)
                .map(|p| p.is_file())
                .unwrap_or(false)
        })
        .map(|m| m.id.clone())
        .collect();
    ModelsView {
        catalog,
        catalog_error,
        installed,
        previous_model_ids,
        workers: desktop_worker_status(),
        data_root: state.paths.root_display(),
        app_version: hewn_core::APP_VERSION.to_string(),
    }
}

#[tauri::command]
fn list_models(state: State<'_, Arc<AppState>>) -> ModelsView {
    models_view(&state)
}

#[tauri::command]
async fn remove_model_cmd(state: State<'_, Arc<AppState>>, model_id: String) -> Result<ModelsView, String> {
    // Removing waits on the cross-process model-store lock and garbage-collects blobs, so run it
    // on a blocking worker thread rather than the UI thread.
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Block removing a model while the app's serialized download slot is held.
        if s.lock().download_cancel.is_some() {
            return Err("Wait for or cancel the active download before removing models.".into());
        }
        remove_model(&s.paths, &model_id).map_err(|e| e.to_string())?;
        // If rewrite was enabled and no rewrite model remains, fall back to dictation-only.
        let mut inner = s.lock();
        if inner.settings.rewrite_enabled && rewrite_ready(&s).is_none() {
            inner.settings.rewrite_enabled = false;
            let _ = save_app_settings(&s.paths, &inner.settings);
        }
        drop(inner);
        Ok(models_view(&s))
    })
    .await
    .map_err(|e| format!("remove task failed: {e}"))?
}

#[tauri::command]
async fn verify_model_cmd(state: State<'_, Arc<AppState>>, model_id: String) -> Result<ModelsView, String> {
    // Hashing a multi-hundred-MB weight file must never run on the UI thread.
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        verify_model(&s.paths, &model_id).map_err(|e| e.to_string())?;
        Ok(models_view(&s))
    })
    .await
    .map_err(|e| format!("verification task failed: {e}"))?
}

#[tauri::command]
async fn rollback_model_cmd(state: State<'_, Arc<AppState>>, model_id: String) -> Result<ModelsView, String> {
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        rollback_model(&s.paths, &model_id).map_err(|e| e.to_string())?;
        Ok(models_view(&s))
    })
    .await
    .map_err(|e| format!("rollback task failed: {e}"))?
}

#[tauri::command]
async fn import_model_cmd(
    state: State<'_, Arc<AppState>>,
    path: String,
    kind: ModelKind,
    name: Option<String>,
) -> Result<ModelsView, String> {
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let model = import_model(&s.paths, std::path::Path::new(&path), kind, name.as_deref())
            .map_err(|e| e.to_string())?;
        // Verify the copied blob (hash) in the same blocking task, not on the UI thread.
        verify_model(&s.paths, &model.id).map_err(|e| e.to_string())?;
        Ok(models_view(&s))
    })
    .await
    .map_err(|e| format!("import task failed: {e}"))?
}

#[tauri::command]
fn get_download(state: State<'_, Arc<AppState>>) -> Option<DownloadView> {
    state.lock().download.clone()
}

#[tauri::command]
fn cancel_download(state: State<'_, Arc<AppState>>) -> bool {
    let inner = state.lock();
    if let Some(flag) = inner.download_cancel.as_ref() {
        flag.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

/// Serializes model downloads: the slot is an owned token stored in `Inner::download_cancel`.
/// Claiming and releasing compare the Arc identity so one task can never clear another's slot.
fn try_claim_download_slot(slot: &mut Option<Arc<AtomicBool>>, token: &Arc<AtomicBool>) -> bool {
    if slot.is_some() {
        return false;
    }
    *slot = Some(token.clone());
    true
}

fn release_download_slot(slot: &mut Option<Arc<AtomicBool>>, token: &Arc<AtomicBool>) -> bool {
    if slot.as_ref().is_some_and(|active| Arc::ptr_eq(active, token)) {
        *slot = None;
        true
    } else {
        false
    }
}

fn download_view_from_progress(job_id: &str, model_id: &str, p: &DownloadProgress) -> DownloadView {
    let phase = match p.state {
        DownloadState::Downloading => DownloadPhase::Downloading,
        DownloadState::Verifying => DownloadPhase::Verifying,
        DownloadState::Installed => DownloadPhase::Installed,
        DownloadState::Failed => DownloadPhase::Failed,
        DownloadState::Cancelled => DownloadPhase::Cancelled,
    };
    DownloadView {
        job_id: job_id.to_string(),
        model_id: model_id.to_string(),
        phase,
        file_name: p.file_name.clone(),
        file_index: p.file_index,
        file_count: p.file_count,
        bytes_done: p.bytes_done,
        bytes_total: p.bytes_total,
        overall_done: p.overall_done,
        overall_total: p.overall_total,
        message: p.message.clone(),
    }
}

fn finish_download_view(mut view: DownloadView, phase: DownloadPhase, message: Option<String>) -> DownloadView {
    view.phase = phase;
    view.message = message;
    view
}

/// Explicit, user-initiated download from the verified static catalog. Nothing calls this
/// automatically from dictation or navigation.
#[tauri::command]
async fn start_download(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    model_id: String,
) -> Result<DownloadView, String> {
    let s = state.inner().clone();
    if s.lock().download_cancel.is_some() {
        return Err("A local model download is already in progress.".into());
    }
    let verified = embedded_catalog().map_err(|e| format!("catalog verification failed: {e}"))?;
    let entry: ModelEntry = verified
        .catalog
        .models
        .iter()
        .find(|m| m.id == model_id)
        .cloned()
        .ok_or_else(|| format!("{model_id} is not in the verified catalog"))?;
    // Checking an existing installed blob means hashing up to ~300 MB; do it on a blocking
    // worker thread rather than the UI thread.
    let pre_s = s.clone();
    let pre_id = entry.id.clone();
    let already_installed = tauri::async_runtime::spawn_blocking(move || {
        if let Ok(existing) = load_installed(&pre_s.paths, &pre_id) {
            verify_model(&pre_s.paths, &existing.id).is_ok()
        } else {
            false
        }
    })
    .await
    .unwrap_or(false);
    if already_installed {
        return Err(format!("{} is already installed and verified.", entry.display_name));
    }
    check_entry_compatibility(&entry).map_err(|e| e.to_string())?;
    let job_id = format!("dl-{}-{}", now_unix(), s.job_counter.fetch_add(1, Ordering::SeqCst));
    let cancel = Arc::new(AtomicBool::new(false));
    let view = DownloadView {
        job_id: job_id.clone(),
        model_id: entry.id.clone(),
        phase: DownloadPhase::Starting,
        file_name: entry.files.first().map(|f| f.name.clone()).unwrap_or_default(),
        file_index: 0,
        file_count: entry.files.len(),
        bytes_done: 0,
        bytes_total: entry.download_size_bytes,
        overall_done: 0,
        overall_total: entry.download_size_bytes,
        message: Some("Preparing explicit download".into()),
    };
    {
        // Authoritative serialized claim: concurrent start_download calls that passed the earlier
        // non-blocking check and pre-verification still cannot both enter the download task.
        let mut inner = s.lock();
        if !try_claim_download_slot(&mut inner.download_cancel, &cancel) {
            return Err("A local model download is already in progress.".into());
        }
        inner.download = Some(view.clone());
    }
    emit_download(&app, &view);

    let app_task = app.clone();
    let s_task = s.clone();
    let sequence = verified.catalog.sequence;
    let job_task = job_id.clone();
    let entry_task = entry.clone();
    let cancel_for_slot = cancel.clone();
    tauri::async_runtime::spawn(async move {
        let app_progress = app_task.clone();
        let s_progress = s_task.clone();
        let job_progress = job_task.clone();
        let entry_progress = entry_task.clone();
        let entry_for_task = entry_task.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            let service = DownloadService::approved();
            let mut progress = |ev: DownloadProgress| {
                // Ignore late progress events after the user cancelled; the task ends with the
                // canonical final state below.
                let view = download_view_from_progress(
                    &job_progress,
                    &entry_progress.id,
                    &ev,
                );
                if ev.state == DownloadState::Installed {
                    // Stamped installed only after the verification pass below.
                    return;
                }
                s_progress.lock().download = Some(view.clone());
                let _ = app_progress.emit(EVENT_DOWNLOAD, view);
            };
            let fetched = fetch_catalog_model(&s_progress.paths, &entry_for_task, sequence, &service, &job_progress, &mut progress, &cancel)?;
            verify_model(&s_progress.paths, &fetched.id)
        })
        .await;
        let (final_view, verified_ok) = match result {
            Ok(Ok(model)) => (
                DownloadView {
                    job_id: job_task.clone(),
                    model_id: model_id.clone(),
                    phase: DownloadPhase::Installed,
                    file_name: entry_task.files.first().map(|f| f.name.clone()).unwrap_or_default(),
                    file_index: entry_task.files.len().saturating_sub(1),
                    file_count: entry_task.files.len(),
                    bytes_done: entry_task.download_size_bytes,
                    bytes_total: entry_task.download_size_bytes,
                    overall_done: entry_task.download_size_bytes,
                    overall_total: entry_task.download_size_bytes,
                    message: Some(format!("Installed and verified {}", model.display_name)),
                },
                true,
            ),
            Ok(Err(e)) => {
                let phase = if e.to_string().to_lowercase().contains("cancel") {
                    DownloadPhase::Cancelled
                } else {
                    DownloadPhase::Failed
                };
                let v = s_task.lock().download.clone().unwrap_or_else(|| DownloadView {
                    job_id: job_task.clone(),
                    model_id: model_id.clone(),
                    phase,
                    file_name: entry_task.files.first().map(|f| f.name.clone()).unwrap_or_default(),
                    file_index: 0,
                    file_count: entry_task.files.len(),
                    bytes_done: 0,
                    bytes_total: entry_task.download_size_bytes,
                    overall_done: 0,
                    overall_total: entry_task.download_size_bytes,
                    message: None,
                });
                (finish_download_view(v, phase, Some(e.to_string())), false)
            }
            Err(join_err) => {
                let v = s_task.lock().download.clone().unwrap_or_else(|| DownloadView {
                    job_id: job_task.clone(),
                    model_id: model_id.clone(),
                    phase: DownloadPhase::Failed,
                    file_name: entry_task.files.first().map(|f| f.name.clone()).unwrap_or_default(),
                    file_index: 0,
                    file_count: entry_task.files.len(),
                    bytes_done: 0,
                    bytes_total: entry_task.download_size_bytes,
                    overall_done: 0,
                    overall_total: entry_task.download_size_bytes,
                    message: None,
                });
                (finish_download_view(v, DownloadPhase::Failed, Some(format!("download task failed: {join_err}"))), false)
            }
        };
        let mut inner = s_task.lock();
        inner.download = Some(final_view.clone());
        release_download_slot(&mut inner.download_cancel, &cancel_for_slot);
        drop(inner);
        emit_download(&app_task, &final_view);
        if verified_ok {
            // If this was the curated rewrite model and rewrites are already enabled in settings,
            // nothing else is required: the next dictation picks it up.
            let _ = entry_task.kind;
        }
    });

    Ok(view)
}

// ---------------------------------------------------------------------------------------------
// Delivery (clipboard + optional direct paste)
// ---------------------------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn execute_delivery(state: &AppState, target: Option<&CapturedTarget>, text: &str) -> InsertionReceipt {
    let _ = state;
    let (focus_change, secure_now, accessible, target_captured) = match target {
        Some(t) => {
            let check = macos::verify_target(t);
            (check.change, check.secure_now, check.accessible, true)
        }
        None => (FocusChange::Unknown, false, macos::accessibility_trusted(false), false),
    };
    let plan = plan_insertion(InsertionContext {
        target_captured,
        accessibility_trusted: accessible,
        direct_paste_supported: true,
        clipboard_available: true,
        focus_change,
        secure_field_now: secure_now,
        session_current: true,
    });

    match plan {
        InsertionPlan::DirectPaste => {
            let captured = target.expect("direct paste requires a captured target");
            // Pre-write focus/caret re-check. verify_target requires the same app, focused AX
            // element and selected/caret range as at shortcut press.
            let pre = macos::verify_target(captured);
            if pre.change != FocusChange::Same || pre.secure_now || !pre.accessible {
                let reason = if pre.secure_now {
                    FallbackReason::SecureField
                } else if pre.change != FocusChange::Same {
                    FallbackReason::TargetChanged
                } else {
                    FallbackReason::FocusUnknown
                };
                return clipboard_copy_receipt(reason, text);
            }
            let Some(caret) = captured.info.selected_range else {
                return clipboard_copy_receipt(FallbackReason::FieldVerificationUnavailable, text);
            };
            // Single clipboard write attempt for this paste. If it fails, do NOT call
            // write_clipboard_text again: clearContents already ran on the first attempt, and an
            // unconditional retry would clear the pasteboard again. Return an honest manual-only
            // receipt instead.
            let count = match macos::write_clipboard_text(text) {
                Ok(c) => c,
                Err(_) => return clipboard_write_failed_receipt(),
            };

            // Immediate pre-dispatch gate. In this order and as close to the paste event as
            // possible: (1) re-confirm focus and caret are unchanged, (2) read the field's
            // baseline text NOW (never from shortcut-press time), (3) compute the exact full
            // text expected after pasting over the selection, (4) reject a no-op expectation
            // that could not prove a paste landed, (5) confirm Afterquill still owns the clipboard
            // write. If any check fails, do not post and never overwrite a newer clipboard.
            let pre_post = macos::verify_target(captured);
            if pre_post.change != FocusChange::Same || pre_post.secure_now || !pre_post.accessible {
                let reason = if pre_post.secure_now {
                    FallbackReason::SecureField
                } else if pre_post.change != FocusChange::Same {
                    FallbackReason::TargetChanged
                } else {
                    FallbackReason::FocusUnknown
                };
                return fallback_after_clipboard_write(count, reason, text);
            }
            let Some(baseline) = macos::observed_value(captured) else {
                // Field text cannot be read (or focus changed between checks): pasting would be
                // unverifiable, so report the copied transcript instead.
                return fallback_after_clipboard_write(
                    count,
                    FallbackReason::FieldVerificationUnavailable,
                    text,
                );
            };
            let Some(expected) = expected_text_after_paste(&baseline, caret, text) else {
                return fallback_after_clipboard_write(
                    count,
                    FallbackReason::FieldVerificationUnavailable,
                    text,
                );
            };
            if expected == baseline {
                // The expected post-paste text is identical to the pre-paste baseline, so a
                // post-dispatch equality check could never distinguish a real paste from a
                // dropped one. Do not count that as success or post unverifiably.
                return fallback_after_clipboard_write(
                    count,
                    FallbackReason::PasteNotObservable,
                    text,
                );
            }
            if !macos::still_owns_clipboard(count, text) {
                // Another app replaced the clipboard after our write: preserve it, do not post.
                return clipboard_ownership_lost_receipt(FallbackReason::ClipboardOwnershipLost);
            }
            if !macos::send_paste_shortcut() {
                return fallback_after_clipboard_write(
                    count,
                    FallbackReason::DirectPasteUnsupported,
                    text,
                );
            }

            // Confirmation requires the field's AXValue to equal exactly the expected resulting
            // text (nothing weaker counts as success). If focus is lost, the value is
            // unavailable, or the value changes to something else, completion is uncertain.
            let mut landed = false;
            for _ in 0..16 {
                std::thread::sleep(Duration::from_millis(40));
                match macos::observed_value(captured) {
                    Some(after) if after == expected => {
                        landed = true;
                        break;
                    }
                    Some(after) if after == baseline => {
                        // No change observed yet; keep waiting briefly while we own the clipboard.
                    }
                    Some(_) => {
                        // Field changed to unexpected text: do not restore the clipboard.
                        break;
                    }
                    None => {
                        // Focus moved or AXValue became unavailable: unconfirmed.
                        break;
                    }
                }
                if !macos::still_owns_clipboard(count, text) {
                    break;
                }
            }

            let still_ours = macos::still_owns_clipboard(count, text);
            if !landed {
                let transcript_on_clipboard = still_ours && macos::clipboard_has_text(text);
                let flags = unconfirmed_paste_clipboard_flags(transcript_on_clipboard);
                let detail = if transcript_on_clipboard {
                    "Afterquill sent the paste but could not confirm the expected text appeared in the original field. If the text is missing, press ⌘V — the transcript is still on your clipboard. Do not paste twice if it is already there.".to_string()
                } else {
                    "Afterquill sent the paste but could not confirm it landed, and another app changed the clipboard, so Afterquill left the newer clipboard contents untouched. Check the field; if the text is missing, copy it again from Afterquill Review.".to_string()
                };
                return InsertionReceipt {
                    mode: if transcript_on_clipboard {
                        ReceiptMode::ClipboardCopy
                    } else {
                        ReceiptMode::ManualOnly
                    },
                    pasted: false,
                    copied_to_clipboard: flags.copied_to_clipboard,
                    clipboard_restored: flags.clipboard_restored,
                    manual_paste_required: flags.manual_paste_required,
                    reason: if transcript_on_clipboard {
                        None
                    } else {
                        Some(FallbackReason::ClipboardOwnershipLost)
                    },
                    headline: if transcript_on_clipboard {
                        "Paste sent — check the field".into()
                    } else {
                        "Paste unconfirmed".into()
                    },
                    detail,
                };
            }

            // Paste confirmed at the target. Afterquill deliberately does NOT restore the previous
            // clipboard: NSPasteboard has no ownership-checked replace primitive, so a
            // check-then-clear restore could erase a newer clipboard written by another app in
            // between. Leave the transcript on the clipboard and describe that explicitly. If
            // another app changed the clipboard after the paste, leave its newer contents alone.
            let transcript_on_clipboard = macos::clipboard_has_text(text);
            let flags = confirmed_paste_clipboard_flags(transcript_on_clipboard);
            let detail = if still_ours && transcript_on_clipboard {
                "Pasted once at the cursor in the original field; the expected text was confirmed. The transcript remains on your clipboard; Afterquill does not automatically restore your previous clipboard.".to_string()
            } else if transcript_on_clipboard {
                "Pasted once at the cursor in the original field; the expected text was confirmed. Another app changed the clipboard after the paste, so Afterquill left it untouched.".to_string()
            } else {
                "Pasted once at the cursor in the original field; the expected text was confirmed. Another app changed the clipboard after the paste, so Afterquill left the newer clipboard contents untouched; the transcript is not on your clipboard.".to_string()
            };
            InsertionReceipt {
                mode: ReceiptMode::DirectPaste,
                pasted: true,
                copied_to_clipboard: flags.copied_to_clipboard,
                clipboard_restored: flags.clipboard_restored,
                manual_paste_required: flags.manual_paste_required,
                reason: None,
                headline: "Inserted at the cursor".into(),
                detail,
            }
        }
        InsertionPlan::ClipboardCopy { reason, .. } => clipboard_copy_receipt(reason, text),
        InsertionPlan::ManualOnly { reason, .. } => InsertionReceipt {
            mode: ReceiptMode::ManualOnly,
            pasted: false,
            copied_to_clipboard: false,
            clipboard_restored: None,
            manual_paste_required: true,
            reason: Some(reason),
            headline: "Copy the transcript".into(),
            detail: format!("{} Select and copy the transcript from Afterquill.", reason.message()),
        },
    }
}

/// Receipt when the single clipboard write attempt fails. No automatic retry is made because
/// `write_clipboard_text` already cleared the pasteboard once; retrying unconditionally could
/// clear newer clipboard contents again.
#[cfg(target_os = "macos")]
fn clipboard_write_failed_receipt() -> InsertionReceipt {
    InsertionReceipt {
        mode: ReceiptMode::ManualOnly,
        pasted: false,
        copied_to_clipboard: false,
        clipboard_restored: None,
        manual_paste_required: true,
        reason: Some(FallbackReason::ClipboardUnavailable),
        headline: "Clipboard unavailable".into(),
        detail: "Afterquill could not write the transcript to the clipboard and did not retry, to avoid clearing the clipboard again. Select and copy the transcript from Afterquill.".into(),
    }
}

/// Fallback that has not written the clipboard yet: make exactly one write attempt and report it
/// as copied, or fail honestly without retrying if macOS refuses the write.
#[cfg(target_os = "macos")]
fn clipboard_copy_receipt(reason: FallbackReason, text: &str) -> InsertionReceipt {
    clipboard_copy_receipt_with(reason, text, macos::write_clipboard_text)
}

#[cfg(target_os = "macos")]
fn clipboard_copy_receipt_with(
    reason: FallbackReason,
    text: &str,
    mut write: impl FnMut(&str) -> Result<isize, String>,
) -> InsertionReceipt {
    match write(text) {
        Ok(_) => InsertionReceipt {
            mode: ReceiptMode::ClipboardCopy,
            pasted: false,
            copied_to_clipboard: true,
            clipboard_restored: None,
            manual_paste_required: true,
            reason: Some(reason),
            headline: "Copied — press ⌘V to paste".into(),
            detail: format!(
                "{} The transcript is on your clipboard; switch back to your original field and press ⌘V to paste it.",
                reason.message()
            ),
        },
        Err(_) => clipboard_write_failed_receipt(),
    }
}

/// A paste attempt already wrote the transcript to the clipboard. Never overwrite a newer
/// clipboard written by another app; if Afterquill still owns the write, report it as copied without
/// rewriting, otherwise return an honest manual-only receipt explaining what happened.
#[cfg(target_os = "macos")]
fn fallback_after_clipboard_write(
    count: isize,
    reason: FallbackReason,
    text: &str,
) -> InsertionReceipt {
    if macos::still_owns_clipboard(count, text) {
        InsertionReceipt {
            mode: ReceiptMode::ClipboardCopy,
            pasted: false,
            copied_to_clipboard: true,
            clipboard_restored: None,
            manual_paste_required: true,
            reason: Some(reason),
            headline: "Copied — press ⌘V to paste".into(),
            detail: format!(
                "{} The transcript is on your clipboard; switch back to your original field and press ⌘V to paste it.",
                reason.message()
            ),
        }
    } else {
        clipboard_ownership_lost_receipt(reason)
    }
}

/// Receipt used when another app changed the clipboard after Afterquill's write: the newer clipboard
/// contents are preserved untouched and the transcript is not claimed as copied.
#[cfg(target_os = "macos")]
fn clipboard_ownership_lost_receipt(reason: FallbackReason) -> InsertionReceipt {
    let detail = if reason == FallbackReason::ClipboardOwnershipLost {
        "Another app changed the clipboard before Afterquill could paste, so Afterquill did not paste and left the newer clipboard contents untouched. The transcript is still in Afterquill Review; select and copy it if you need it.".to_string()
    } else {
        format!(
            "{} Another app changed the clipboard before Afterquill could finish, so Afterquill left the newer clipboard contents untouched. The transcript is still in Afterquill Review; select and copy it if you need it.",
            reason.message()
        )
    };
    InsertionReceipt {
        mode: ReceiptMode::ManualOnly,
        pasted: false,
        copied_to_clipboard: false,
        clipboard_restored: None,
        manual_paste_required: true,
        reason: Some(FallbackReason::ClipboardOwnershipLost),
        headline: "Clipboard changed — not copied".into(),
        detail,
    }
}

#[cfg(not(target_os = "macos"))]
fn execute_delivery(_state: &AppState, _target: Option<&()>, _text: &str) -> InsertionReceipt {
    InsertionReceipt {
        mode: ReceiptMode::ManualOnly,
        pasted: false,
        copied_to_clipboard: false,
        clipboard_restored: None,
        manual_paste_required: true,
        reason: Some(FallbackReason::DirectPasteUnsupported),
        headline: "Clipboard delivery is not implemented on this platform yet".into(),
        detail: "Copy the transcript from Afterquill manually.".into(),
    }
}

// ---------------------------------------------------------------------------------------------
// Overlay + window control
// ---------------------------------------------------------------------------------------------

fn show_overlay(app: &AppHandle) {
    let Some(window) = app.get_webview_window("overlay") else {
        return;
    };
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let size = monitor.size();
        let pos = monitor.position();
        let w = 452.0f64;
        let x = pos.x as f64 + ((size.width as f64) - w * scale).max(0.0) / 2.0;
        let y = pos.y as f64 + 72.0 * scale;
        let _ = window.set_position(tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32));
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(ptr) = window.ns_window() {
            macos::order_front_without_activating(ptr);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window.show();
    }
}

fn hide_overlay(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("overlay") {
        let _ = window.hide();
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn schedule_overlay_hide(app: AppHandle, session_id: String, generation: u64, delay_ms: u64) {
    tauri::async_runtime::spawn(async move {
        tokio_sleep(delay_ms).await;
        let state = app.state::<Arc<AppState>>().inner().clone();
        let still_current = state
            .lock()
            .session
            .as_ref()
            .map(|s| s.view.id == session_id && s.view.generation == generation)
            .unwrap_or(false);
        if still_current && !state.recording.is_recording() {
            hide_overlay(&app);
        }
    });
}

/// Minimal async timer: uses Tokio's timer wheel via Tauri's async runtime instead of blocking
/// a thread for the duration of overlay hides or the capture watchdog.
async fn tokio_sleep(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// Esc is a global cancel key only while the current session is live in Recording or
/// Transcribing and has not been cancelled. Derived from session state, never caller booleans.
fn escape_needed_for_session(stage: Option<SessionStage>, cancelled: bool) -> bool {
    !cancelled && matches!(stage, Some(SessionStage::Recording | SessionStage::Transcribing))
}

fn escape_needed_now(state: &AppState) -> bool {
    let inner = state.lock();
    match inner.session.as_ref() {
        Some(session) => escape_needed_for_session(
            Some(session.view.stage),
            session.cancel.load(Ordering::SeqCst),
        ),
        None => false,
    }
}

/// Request a deferred reconciliation after any session lifecycle transition. Callers MUST NOT
/// hold the session mutex (or be inside a global-shortcut handler doing main-thread work
/// synchronously): the actual register/unregister is marshalled to the main thread on a later
/// turn and re-derived from the latest session state.
fn schedule_escape_reconcile(app: &AppHandle, state: &Arc<AppState>) {
    state.escape_request_seq.fetch_add(1, Ordering::SeqCst);
    let app_main = app.clone();
    let state_main = state.clone();
    tauri::async_runtime::spawn(async move {
        let app_for_main = app_main.clone();
        let state_for_main = state_main.clone();
        let _ = app_main.run_on_main_thread(move || {
            reconcile_escape_on_main(&app_for_main, &state_for_main);
        });
    });
}

/// Main-thread reconciliation loop. Reads the latest request sequence and current session
/// state under the lock (never while callers hold it), applies registration only when the
/// derived state differs from what is applied, and loops if another transition arrived while
/// on the main thread so rapid transitions always converge to the newest session state.
fn reconcile_escape_on_main(app: &AppHandle, state: &Arc<AppState>) {
    loop {
        let request = state.escape_request_seq.load(Ordering::SeqCst);
        if request == state.escape_applied_seq.load(Ordering::SeqCst) {
            return;
        }
        let desired = escape_needed_now(state);
        let applied = state.escape_applied.load(Ordering::SeqCst);
        if desired != applied {
            let esc = Shortcut::new(None, Code::Escape);
            let result = if desired {
                app.global_shortcut().register(esc)
            } else {
                app.global_shortcut().unregister(esc)
            };
            let normalized_ok = match &result {
                Ok(()) => true,
                Err(e) => {
                    let text = e.to_string().to_ascii_lowercase();
                    text.contains("already") || text.contains("not registered")
                }
            };
            if !normalized_ok {
                // Esc could not be registered/unregistered (for example taken by another app);
                // leave applied unchanged and stop retrying instead of spinning.
                return;
            }
            state.escape_applied.store(desired, Ordering::SeqCst);
        }
        state.escape_applied_seq.store(request, Ordering::SeqCst);
        // If another transaction requested reconciliation while we were on the main thread,
        // loop and derive the newest state.
        if state.escape_request_seq.load(Ordering::SeqCst) == request {
            return;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Session helpers
// ---------------------------------------------------------------------------------------------

fn empty_view(id: String, generation: u64, source: SessionSource) -> SessionView {
    SessionView {
        id,
        generation,
        stage: SessionStage::Error,
        source,
        app_id: None,
        app_name: None,
        target_captured: false,
        preferences: None,
        original_asr: None,
        render: None,
        rewrite: None,
        rewrite_job_id: None,
        rewrite_state: RewriteState::Idle,
        rewrite_error: None,
        error: None,
        insertion: None,
        timings: SessionTimings::default(),
        committed: false,
        created_at_unix: now_unix(),
        trigger_mode: None,
        detected_language: None,
        detection_unknown: false,
    }
}

fn cancel_previous_session(state: &AppState) {
    let mut inner = state.lock();
    if let Some(prev) = inner.session.take() {
        prev.cancel.store(true, Ordering::SeqCst);
        if let Some(token) = prev.rewrite_cancel.as_ref() {
            token.store(true, Ordering::SeqCst);
        }
    }
}

fn install_error_session(
    app: &AppHandle,
    state: &Arc<AppState>,
    id: String,
    generation: u64,
    source: SessionSource,
    error: SessionErrorInfo,
    preferences: Option<ResolvedPreferences>,
) -> SessionView {
    let mut view = empty_view(id, generation, source);
    view.stage = SessionStage::Error;
    view.preferences = preferences;
    view.error = Some(error);
    let active = ActiveSession {
        view: view.clone(),
        #[cfg(target_os = "macos")]
        target: None,
        mode: TriggerMode::Toggle,
        cancel: Arc::new(AtomicBool::new(false)),
        rewrite_cancel: None,
        delivery_claimed: false,
    };
    state.lock().session = Some(active);
    schedule_escape_reconcile(app, state);
    hide_overlay(app);
    emit_session(app, &view);
    view
}

fn fail_active_session(
    app: &AppHandle,
    state: &Arc<AppState>,
    id: &str,
    generation: u64,
    code: &str,
    message: String,
    next_action: NextAction,
    retryable: bool,
    hide_overlay_after_ms: Option<u64>,
) {
    let view = {
        let mut inner = state.lock();
        let Some(session) = inner
            .session
            .as_mut()
            .filter(|s| s.view.id == id && s.view.generation == generation)
        else {
            return;
        };
        session.view.stage = SessionStage::Error;
        session.view.error = Some(SessionErrorInfo {
            code: code.to_string(),
            message,
            next_action,
            retryable,
        });
        session.view.clone()
    };
    // Capture/transcription is finished or failed; Esc is no longer a global cancel key.
    schedule_escape_reconcile(app, state);
    emit_session(app, &view);
    if let Some(delay) = hide_overlay_after_ms {
        schedule_overlay_hide(app.clone(), id.to_string(), generation, delay);
    }
}

fn append_history(state: &AppState, text: &str, app_name: Option<&str>) {
    let mut inner = state.lock();
    if !inner.settings.save_history {
        return;
    }
    let next_index = inner.history.len() + 1;
    inner.history.push(HistoryEntry {
        id: format!("h-{}-{}", now_unix(), next_index),
        created_at_unix: now_unix(),
        app_name: app_name.map(|s| s.to_string()),
        text: text.to_string(),
    });
    if inner.history.len() > store::HISTORY_MAX_ENTRIES {
        let drop = inner.history.len() - store::HISTORY_MAX_ENTRIES;
        inner.history.drain(0..drop);
    }
    let _ = save_history(&state.paths, inner.history.clone());
}

/// Begin a microphone dictation: check prerequisites, capture the destination before any Afterquill
/// window is shown, start audio capture, then display the non-activating overlay.
fn begin_dictation(app: &AppHandle, state: &Arc<AppState>, mode: TriggerMode) -> SessionView {
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let id = format!("mic-{generation}-{}", now_unix());
    cancel_previous_session(state);
    if state.recording.is_recording() {
        state.recording.cancel();
    }

    let source = SessionSource::Microphone;
    let whisper = discover_desktop_worker(WHISPER_BIN);
    let perms = permission_status();

    // Resolve preferences once at shortcut press using the destination app, never our own window.
    #[cfg(target_os = "macos")]
    let captured = macos::capture_target();
    #[cfg(not(target_os = "macos"))]
    let captured: Option<()> = None;

    let (app_id, app_name, resolved) = {
        let inner = state.lock();
        #[cfg(target_os = "macos")]
        let (app_id, app_name) = match &captured {
            Some(t) => (Some(t.info.app_id.clone()), t.info.app_name.clone()),
            None => (None, None),
        };
        #[cfg(not(target_os = "macos"))]
        let (app_id, app_name): (Option<String>, Option<String>) = (None, None);
        let resolved = resolve_preferences(&inner.prefs, &inner.overrides, app_id.as_deref());
        (app_id, app_name, resolved)
    };
    let speech = speech_ready(state, resolved.spoken_language);

    if speech.is_none() {
        let view = install_error_session(
            app,
            state,
            id,
            generation,
            source,
            SessionErrorInfo {
                code: "missingSpeechModel".into(),
                message: "No speech model is installed. Open Setup or Local models to download or import the required speech model; nothing was recorded.".into(),
                next_action: NextAction::OpenModels,
                retryable: true,
            },
            Some(resolved),
        );
        show_main_window(app);
        return view;
    }
    if whisper.is_none() {
        let view = install_error_session(
            app,
            state,
            id,
            generation,
            source,
            SessionErrorInfo {
                code: "missingSpeechWorker".into(),
                message: "The local whisper.cpp worker (whisper-cli) is not available, so dictation cannot run. Reinstall Afterquill or make whisper-cli available; nothing was recorded.".into(),
                next_action: NextAction::OpenModels,
                retryable: true,
            },
            Some(resolved),
        );
        show_main_window(app);
        return view;
    }
    if !perms.microphone_authorized {
        let (message, next) = match perms.microphone.as_str() {
            "notDetermined" => (
                "Microphone access has not been granted yet. Open Afterquill Setup and choose Allow microphone, then try again. Nothing was recorded.".to_string(),
                NextAction::OpenSetup,
            ),
            "denied" | "restricted" => (
                "Microphone access is denied in System Settings. Enable Afterquill under Privacy & Security › Microphone, then try again. Nothing was recorded.".to_string(),
                NextAction::OpenMicSettings,
            ),
            _ => (
                "No microphone input is available on this Mac. Connect an input device and check Privacy & Security › Microphone.".to_string(),
                NextAction::OpenSetup,
            ),
        };
        let view = install_error_session(
            app,
            state,
            id,
            generation,
            source,
            SessionErrorInfo {
                code: "microphonePermission".into(),
                message,
                next_action: next,
                retryable: true,
            },
            Some(resolved),
        );
        show_main_window(app);
        return view;
    }

    if let Err(msg) = state.recording.start() {
        let view = install_error_session(
            app,
            state,
            id,
            generation,
            source,
            SessionErrorInfo {
                code: "microphoneUnavailable".into(),
                message: format!("{msg} Check Privacy & Security › Microphone and your input device, then try again."),
                next_action: NextAction::OpenSetup,
                retryable: true,
            },
            Some(resolved),
        );
        show_main_window(app);
        return view;
    }

    let mut view = empty_view(id.clone(), generation, source);
    view.stage = SessionStage::Recording;
    view.app_id = app_id;
    view.app_name = app_name;
    #[cfg(target_os = "macos")]
    {
        view.target_captured = captured.is_some();
    }
    view.preferences = Some(resolved);
    view.trigger_mode = Some(mode);
    let active = ActiveSession {
        view: view.clone(),
        #[cfg(target_os = "macos")]
        target: captured,
        mode,
        cancel: Arc::new(AtomicBool::new(false)),
        rewrite_cancel: None,
        delivery_claimed: false,
    };
    state.lock().session = Some(active);
    schedule_escape_reconcile(app, state);
    show_overlay(app);
    emit_session(app, &view);
    spawn_capture_watchdog(app, state, view.id.clone(), view.generation);
    view
}

/// Watches a microphone session for the bounded-capture cap (120 s) or a lost key-up event.
/// If the session is still Recording when the cap is reached, it clears the latched hotkey state
/// and finishes transcription with the captured audio instead of leaving dictation stuck.
fn spawn_capture_watchdog(app: &AppHandle, state: &Arc<AppState>, id: String, generation: u64) {
    let app_task = app.clone();
    let state_task = state.clone();
    tauri::async_runtime::spawn(async move {
        let wait = Duration::from_secs(capture::MAX_RECORDING_SECS + 3);
        tokio::time::sleep(wait).await;
        let still_recording = {
            let inner = state_task.lock();
            inner.session.as_ref().is_some_and(|session| {
                session.view.id == id
                    && session.view.generation == generation
                    && session.view.stage == SessionStage::Recording
            })
        };
        if still_recording && state_task.recording.is_recording() {
            state_task.hotkey_down.store(false, Ordering::SeqCst);
            stop_recording_and_transcribe(app_task, state_task);
        }
    });
}

fn stop_recording_and_transcribe(app: AppHandle, state: Arc<AppState>) {
    // Esc stays registered while capture is stopping and transcription is running so the user can
    // cancel a long local transcription (and kill its worker) at any time. It is unregistered
    // only when the session leaves Recording/Transcribing or is explicitly cancelled.
    let session_info = {
        let inner = state.lock();
        inner.session.as_ref().map(|s| {
            (
                s.view.id.clone(),
                s.view.generation,
                s.cancel.clone(),
                s.view.stage,
                s.mode,
            )
        })
    };
    let Some((id, generation, cancel, stage, mode)) = session_info else {
        schedule_escape_reconcile(&app, &state);
        let _ = state.recording.cancel();
        return;
    };
    if stage != SessionStage::Recording {
        let _ = state.recording.cancel();
        let _ = mode;
        return;
    }
    let buffer = match state.recording.stop() {
        Ok(b) => b,
        Err(msg) => {
            fail_active_session(
                &app,
                &state,
                &id,
                generation,
                "captureFailed",
                format!("{msg} Nothing was transcribed."),
                NextAction::RetryDictation,
                true,
                Some(2200),
            );
            return;
        }
    };
    if cancel.load(Ordering::SeqCst) {
        return;
    }
    let duration_ms = buffer.duration_ms();
    if duration_ms < 180 {
        fail_active_session(
            &app,
            &state,
            &id,
            generation,
            "tooShort",
            format!("That was too short to transcribe. Hold {MAIN_SHORTCUT_DISPLAY} while you speak, then release."),
            NextAction::RetryDictation,
            true,
            Some(2600),
        );
        return;
    }

    // Re-check model and worker at transcription time; fall back with a usable error otherwise.
    let language = {
        let mut inner = state.lock();
        let Some(session) = inner
            .session
            .as_mut()
            .filter(|s| s.view.id == id && s.view.generation == generation)
        else {
            return;
        };
        session.view.stage = SessionStage::Transcribing;
        session.view.timings.capture_ms = Some(duration_ms);
        let language = session
            .view
            .preferences
            .as_ref()
            .map(|p| p.spoken_language)
            .unwrap_or(SpokenLanguage::Auto);
        let view = session.view.clone();
        drop(inner);
        emit_session(&app, &view);
        language
    };
    // Stage moved Recording -> Transcribing while Esc stays armed (derived from state).
    schedule_escape_reconcile(&app, &state);

    let Some(model) = speech_ready(&state, language) else {
        fail_active_session(&app, &state, &id, generation, "missingSpeechModel", "The speech model is no longer available. Open Local models to reinstall it; the audio was not sent anywhere.".into(), NextAction::OpenModels, true, Some(3200));
        return;
    };
    let Some(whisper) = discover_desktop_worker(WHISPER_BIN) else {
        fail_active_session(&app, &state, &id, generation, "missingSpeechWorker", "The local whisper-cli worker is not available. Reinstall Afterquill; the audio was not sent anywhere.".into(), NextAction::OpenModels, true, Some(3200));
        return;
    };
    let model_path = match model.primary_path(&state.paths) {
        Ok(p) => p,
        Err(e) => {
            fail_active_session(&app, &state, &id, generation, "missingSpeechModel", format!("The installed speech model could not be opened: {e}"), NextAction::OpenModels, true, None);
            return;
        }
    };

    let large_model = is_large_speech_model(&model);
    let timeout = Duration::from_secs(if large_model { 120 } else { 60 });

    let app_task = app.clone();
    let state_task = state.clone();
    let id_task = id.clone();
    tauri::async_runtime::spawn(async move {
        let s_inner = state_task.clone();
        let tmp_dir = state_task.paths.tmp_dir();
        let wav_path = hewn_runtime::temp::unique_temp_path(&tmp_dir, "capture", Some("wav"));
        let result = tauri::async_runtime::spawn_blocking(move || {
            // write_wav_16k guards partial writes from the moment its exclusive creation succeeds
            // (and removes them on any failure). Only after it succeeds do we arm our caller guard
            // for the whole transcription job.
            if let Err(e) = write_wav_16k(&wav_path, &buffer.samples, buffer.sample_rate) {
                return Err(WorkerError::InvalidOutput(e));
            }
            let _wav_guard = TempGuard::new(&wav_path);
            let outcome = transcribe_wav(&whisper, &model_path, &wav_path, language, timeout, &cancel);
            let _ = s_inner;
            outcome
        })
        .await;
        match result {
            Ok(Ok(output)) => handle_asr_success(app_task, state_task, id_task, generation, output, large_model),
            Ok(Err(err)) => {
                let (code, msg) = match &err {
                    WorkerError::Cancelled => return,
                    WorkerError::TimedOut => ("asrTimeout", "Local transcription timed out and was stopped. Try a shorter phrase.".to_string()),
                    WorkerError::InvalidOutput(m) => ("noSpeech", format!("{m}. Hold {MAIN_SHORTCUT_DISPLAY} while you speak and release when done.")),
                    other => ("asrFailed", format!("Local transcription failed: {other}. Nothing was sent anywhere; try again.")),
                };
                fail_active_session(&app_task, &state_task, &id_task, generation, code, msg, NextAction::RetryDictation, true, Some(3400));
            }
            Err(join_err) => {
                fail_active_session(&app_task, &state_task, &id_task, generation, "asrFailed", format!("The local transcription task stopped unexpectedly ({join_err}). Try again."), NextAction::RetryDictation, true, Some(3400));
            }
        }
    });
}

fn handle_asr_success(
    app: AppHandle,
    state: Arc<AppState>,
    id: String,
    generation: u64,
    output: hewn_runtime::workers::TranscriptionOutput,
    large_model: bool,
) {
    let (prefs, render) = {
        let mut inner = state.lock();
        let glossary_terms = inner.glossary.terms();
        let Some(session) = inner
            .session
            .as_mut()
            .filter(|s| s.view.id == id && s.view.generation == generation)
        else {
            return;
        };
        if session.view.stage != SessionStage::Transcribing || session.cancel.load(Ordering::SeqCst) {
            return;
        }
        let Some(prefs) = session.view.preferences.clone() else {
            return;
        };
        let original = match prefs.spoken_language {
            SpokenLanguage::Te => restore_telugu_script(&output.text),
            _ => output.text.clone(),
        };
        let started = std::time::Instant::now();
        let auto = prefs.spoken_language == SpokenLanguage::Auto;
        let detected = output
            .detected_language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let detection_unknown = auto && detected.is_none();
        let mut render = render_transcript(&RenderInput {
            text: original.clone(),
            preferences: prefs.clone(),
            metadata: RecognitionMetadata {
                detected_language: detected.clone(),
                engine_hint: Some(prefs.spoken_language),
                detection_unknown,
            },
            known_names: Vec::new(),
            glossary_terms,
            pack_versions: PackVersions::builtin(),
        });
        render.add_review_warnings(speech_quality_warnings(
            &original,
            prefs.spoken_language,
            detected.as_deref(),
            SpeechPath::Transcribed { large_model },
        ));
        session.view.original_asr = Some(original);
        session.view.timings.asr_ms = Some(output.elapsed_ms);
        session.view.render = Some(render.clone());
        session.view.timings.render_ms = Some(started.elapsed().as_millis() as u64);
        session.view.detected_language = detected;
        session.view.detection_unknown = detection_unknown;
        session.view.stage = SessionStage::Review;
        (prefs, render)
    };
    // Local transcription finished for this current session: global Esc cancel is over. Called
    // after the session mutex is released (no lock -> main-thread shortcut deadlock).
    schedule_escape_reconcile(&app, &state);
    let _ = prefs;

    if render.status == RenderStatus::Failed {
        let message = render
            .errors
            .first()
            .map(|e| e.message.clone())
            .unwrap_or_else(|| "Rendering failed validation; the original transcript was kept.".into());
        {
            let mut inner = state.lock();
            if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
                session.view.error = Some(SessionErrorInfo {
                    code: "renderFailed".into(),
                    message: format!("{message} Review the original transcript, then copy or insert it explicitly."),
                    next_action: NextAction::None,
                    retryable: false,
                });
            }
        }
        let view = current_view(&state);
        if let Some(v) = view {
            emit_session(&app, &v);
        }
        hide_overlay(&app);
        show_main_window(&app);
        return;
    }
    if render.status == RenderStatus::NeedsReview {
        let view = current_view(&state);
        if let Some(v) = view {
            emit_session(&app, &v);
        }
        hide_overlay(&app);
        show_main_window(&app);
        return;
    }

    // Clean render. Optional local rewrite is strictly opt-in and always opens Review.
    let rewrite_enabled = state.lock().settings.rewrite_enabled;
    let rewrite_possible = rewrite_enabled && rewrite_ready(&state).is_some() && discover_desktop_llama().is_some();
    if rewrite_possible {
        {
            let mut inner = state.lock();
            if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
                session.view.stage = SessionStage::Review;
                session.view.rewrite_state = RewriteState::Running;
            }
        }
        let view = current_view(&state);
        if let Some(v) = view {
            emit_session(&app, &v);
        }
        hide_overlay(&app);
        show_main_window(&app);
        start_rewrite_task(app, state, id, generation);
        return;
    }

    // Default Hex-style flow: insert clean rendered text with no preview or extra click.
    let view = current_view(&state);
    if let Some(v) = view {
        emit_session(&app, &v);
    }
    deliver_auto(app, state, id, generation);
}

fn deliver_auto(app: AppHandle, state: Arc<AppState>, id: String, generation: u64) {
    let (text, target, app_name) = {
        let mut inner = state.lock();
        let Some(session) = inner
            .session
            .as_mut()
            .filter(|s| s.view.id == id && s.view.generation == generation)
        else {
            return;
        };
        let cancelled = session.cancel.load(Ordering::SeqCst) || session.view.stage == SessionStage::Cancelled;
        let Some(text) = session.view.render.as_ref().map(|r| r.rendered.clone()) else {
            return;
        };
        if session.view.render.as_ref().map(|r| r.status != RenderStatus::Rendered).unwrap_or(true) {
            return;
        }
        // Atomically claim delivery (same critical section) so a concurrent Insert or duplicate
        // completion can never dispatch a second paste/copy for this session.
        if try_claim_delivery(session.view.committed, session.delivery_claimed, cancelled).is_err() {
            return;
        }
        session.delivery_claimed = true;
        session.view.stage = SessionStage::Inserting;
        let view = session.view.clone();
        let app_name = session.view.app_name.clone();
        #[cfg(target_os = "macos")]
        let target = session.target.clone();
        #[cfg(not(target_os = "macos"))]
        let target: Option<()> = None;
        drop(inner);
        emit_session(&app, &view);
        (text, target, app_name)
    };

    let receipt = execute_delivery(&state, target.as_ref(), &text);
    let mut finalized: Option<SessionView> = None;
    {
        let mut inner = state.lock();
        let still_current = inner
            .session
            .as_ref()
            .map(|s| s.view.id == id && s.view.generation == generation && !s.cancel.load(Ordering::SeqCst))
            .unwrap_or(false);
        if still_current {
            if let Some(session) = inner.session.as_mut() {
                let delivered = receipt.pasted || receipt.copied_to_clipboard;
                session.view.insertion = Some(receipt.clone());
                session.view.committed = delivered;
                if delivered {
                    session.view.stage = SessionStage::Ready;
                    session.view.error = None;
                } else {
                    // Honest auto-flow error: without a paste or confirmed clipboard copy the
                    // overlay/Home must not fall back to generic "Copied" copy. The rendered
                    // transcript and Open transcript action remain available.
                    session.view.stage = SessionStage::Error;
                    session.view.error = Some(SessionErrorInfo {
                        code: "deliveryNotCompleted".into(),
                        message: format!("{} {}", receipt.headline, receipt.detail),
                        next_action: NextAction::RetryDictation,
                        retryable: true,
                    });
                }
                finalized = Some(session.view.clone());
            }
        }
    }
    if let Some(view) = finalized {
        if view.committed {
            append_history(&state, &text, app_name.as_deref());
        }
        emit_session(&app, &view);
        // A confirmed paste hides quickly; any manual-paste fallback stays visible longer.
        let delay = if receipt.pasted && !receipt.manual_paste_required { 1500 } else { 6500 };
        schedule_overlay_hide(app, id, generation, delay);
    }
}

// ---------------------------------------------------------------------------------------------
// Rewrite (opt-in local model; always explicit commit)
// ---------------------------------------------------------------------------------------------

fn start_rewrite_task(app: AppHandle, state: Arc<AppState>, id: String, generation: u64) {
    let job_id = format!("rw-{}-{}", now_unix(), generation);
    let cancel = Arc::new(AtomicBool::new(false));
    let Some(model) = rewrite_ready(&state) else {
        let mut inner = state.lock();
        if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
            session.view.rewrite_state = RewriteState::Failed;
            session.view.rewrite_error = Some("No local rewrite model is installed. Use dictation only, or download the local rewrite model in Local models.".into());
            let view = session.view.clone();
            drop(inner);
            emit_session(&app, &view);
        }
        return;
    };
    let Some(llama) = discover_desktop_llama() else {
        let mut inner = state.lock();
        if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
            session.view.rewrite_state = RewriteState::Failed;
            session.view.rewrite_error = Some("The local llama.cpp completion worker is not available. Use dictation only.".into());
            let view = session.view.clone();
            drop(inner);
            emit_session(&app, &view);
        }
        return;
    };
    let Some(template) = model.prompt_template() else {
        let mut inner = state.lock();
        if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
            session.view.rewrite_state = RewriteState::Failed;
            session.view.rewrite_error = Some("The installed rewrite model does not declare a supported chat template. Use dictation only.".into());
            let view = session.view.clone();
            drop(inner);
            emit_session(&app, &view);
        }
        return;
    };
    let model_path = match model.primary_path(&state.paths) {
        Ok(p) => p,
        Err(e) => {
            let mut inner = state.lock();
            if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
                session.view.rewrite_state = RewriteState::Failed;
                session.view.rewrite_error = Some(format!("The rewrite model files are unavailable ({e}). Use dictation only."));
                let view = session.view.clone();
                drop(inner);
                emit_session(&app, &view);
            }
            return;
        }
    };

    let prompt_and_meta = {
        let mut inner = state.lock();
        let terms = inner.glossary.terms();
        let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) else {
            return;
        };
        if session.view.stage == SessionStage::Cancelled
            || session.cancel.load(Ordering::SeqCst)
            || session.view.committed
            || session.delivery_claimed
        {
            return;
        }
        let Some(render) = session.view.render.clone() else {
            return;
        };
        let Some(prefs) = session.view.preferences.clone() else {
            return;
        };
        if render.status == RenderStatus::Failed {
            session.view.rewrite_state = RewriteState::Failed;
            session.view.rewrite_error = Some("Rendering failed validation, so a rewrite is not attempted. Review or copy the original transcript.".into());
            let view = session.view.clone();
            drop(inner);
            emit_session(&app, &view);
            return;
        }
        if let Some(prev) = session.rewrite_cancel.take() {
            prev.store(true, Ordering::SeqCst);
        }
        match build_rewrite_prompt(&render.rendered, &prefs, &terms) {
            Ok(prompt) => {
                session.rewrite_cancel = Some(cancel.clone());
                session.view.rewrite_job_id = Some(job_id.clone());
                session.view.rewrite_state = RewriteState::Running;
                session.view.rewrite_error = None;
                session.view.rewrite = None;
                let view = session.view.clone();
                (prompt, prefs, terms, view)
            }
            Err(e) => {
                session.view.rewrite_state = RewriteState::Failed;
                session.view.rewrite_error = Some(format!("{e}. Use dictation only or copy the rendered draft."));
                let view = session.view.clone();
                drop(inner);
                emit_session(&app, &view);
                return;
            }
        }
    };
    let (prompt, prefs, terms, view) = prompt_and_meta;
    emit_session(&app, &view);

    let app_task = app.clone();
    let state_task = state.clone();
    let id_task = id.clone();
    let job_task = job_id.clone();
    let temp_dir = state.paths.tmp_dir();
    tauri::async_runtime::spawn(async move {
        let cancel_thread = cancel.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            rewrite_with_llama(
                &llama,
                &model_path,
                &prompt,
                template,
                &temp_dir,
                Duration::from_millis(REWRITE_DEADLINE_MS),
                &cancel_thread,
            )
        })
        .await;
        handle_rewrite_result(app_task, state_task, id_task, generation, job_task, prefs, terms, result);
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_rewrite_result<E: std::fmt::Display>(
    app: AppHandle,
    state: Arc<AppState>,
    id: String,
    generation: u64,
    job_id: String,
    prefs: ResolvedPreferences,
    terms: Vec<String>,
    result: Result<Result<String, WorkerError>, E>,
) {
    let mut inner = state.lock();
    let Some(session) = inner
        .session
        .as_mut()
        .filter(|s| s.view.id == id && s.view.generation == generation)
    else {
        return;
    };
    // Ignore late results after cancellation or a newer rewrite job.
    if session.view.rewrite_job_id.as_deref() != Some(job_id.as_str()) {
        return;
    }
    let was_cancelled = session.rewrite_cancel.as_ref().map(|t| t.load(Ordering::SeqCst)).unwrap_or(false)
        || session.view.rewrite_state == RewriteState::Cancelled;
    session.view.rewrite_job_id = None;
    session.rewrite_cancel = None;
    if was_cancelled {
        return;
    }
    let started = std::time::Instant::now();
    let _ = started;
    match result {
        Ok(Ok(raw)) => {
            let Some(render) = session.view.render.clone() else {
                return;
            };
            let review = validate_rewrite(&render.rendered, &raw, &prefs, &terms);
            session.view.rewrite = Some(review);
            session.view.rewrite_state = RewriteState::Done;
            session.view.rewrite_error = None;
        }
        Ok(Err(WorkerError::Cancelled)) => {
            session.view.rewrite_state = RewriteState::Cancelled;
            session.view.rewrite_error = Some("Rewrite cancelled. The rendered draft is still available.".into());
        }
        Ok(Err(WorkerError::TimedOut)) => {
            session.view.rewrite_state = RewriteState::Failed;
            session.view.rewrite_error = Some("The local rewrite timed out and was stopped. Use the rendered draft or copy it; you can retry the rewrite.".into());
        }
        Ok(Err(other)) => {
            session.view.rewrite_state = RewriteState::Failed;
            session.view.rewrite_error = Some(format!("Local rewrite failed: {other}. The rendered draft is unchanged and available to insert or copy."));
        }
        Err(join_err) => {
            session.view.rewrite_state = RewriteState::Failed;
            session.view.rewrite_error = Some(format!("The local rewrite task stopped unexpectedly ({join_err}). The rendered draft is unchanged."));
        }
    }
    let view = session.view.clone();
    drop(inner);
    emit_session(&app, &view);
}

// ---------------------------------------------------------------------------------------------
// Tauri commands: dictation session and review
// ---------------------------------------------------------------------------------------------

#[tauri::command]
fn start_dictation(app: AppHandle, state: State<'_, Arc<AppState>>) -> SessionView {
    let s = state.inner().clone();
    if s.recording.is_recording() {
        stop_recording_and_transcribe(app, s.clone());
        return current_view(&s).unwrap_or_else(|| empty_view(format!("ui-{}", s.generation.load(Ordering::SeqCst)), s.generation.load(Ordering::SeqCst), SessionSource::Microphone));
    }
    begin_dictation(&app, &s, TriggerMode::Toggle)
}

#[tauri::command]
fn stop_dictation(app: AppHandle, state: State<'_, Arc<AppState>>) {
    let s = state.inner().clone();
    if s.recording.is_recording() {
        stop_recording_and_transcribe(app, s);
    }
}

#[tauri::command]
fn get_session(state: State<'_, Arc<AppState>>) -> Option<SessionView> {
    current_view(&state)
}

#[tauri::command]
fn get_audio_level(state: State<'_, Arc<AppState>>) -> AudioLevel {
    AudioLevel {
        level: state.recording.level(),
        elapsed_ms: state.recording.elapsed_ms(),
        recording: state.recording.is_recording(),
    }
}

fn make_terms(state: &AppState) -> Vec<String> {
    state.lock().glossary.terms()
}

fn render_for_prefs(state: &AppState, text: &str, prefs: &ResolvedPreferences) -> RenderResult {
    render_transcript(&RenderInput {
        text: text.to_string(),
        preferences: prefs.clone(),
        metadata: RecognitionMetadata {
            detected_language: None,
            engine_hint: Some(prefs.spoken_language),
            detection_unknown: false,
        },
        known_names: Vec::new(),
        glossary_terms: make_terms(state),
        pack_versions: PackVersions::builtin(),
    })
}

/// Render a sample with the live renderer using current (or overridden) preferences. Used for
/// live Hindi/Kannada examples in settings and the reviewable typed-text flow.
#[tauri::command]
fn render_text(
    state: State<'_, Arc<AppState>>,
    text: String,
    overrides: Option<RenderOverrides>,
) -> RenderResult {
    let inner = state.lock();
    let ov = overrides.unwrap_or_default();
    let mut prefs = resolve_preferences(&inner.prefs, &inner.overrides, ov.app_id.as_deref());
    if let Some(v) = ov.spoken_language {
        prefs.spoken_language = v;
    }
    if let Some(v) = ov.hi_script {
        prefs.hi_script = v;
    }
    if let Some(v) = ov.kn_script {
        prefs.kn_script = v;
    }
    let terms: Vec<String> = inner.glossary.terms();
    drop(inner);
    render_transcript(&RenderInput {
        text,
        preferences: prefs,
        metadata: RecognitionMetadata::default(),
        known_names: Vec::new(),
        glossary_terms: terms,
        pack_versions: PackVersions::builtin(),
    })
}

/// Synthetic typed text through the real renderer, opening Review without any microphone or
/// model. Clearly a test/text-entry path, not dictation: no automatic insertion occurs.
#[tauri::command]
fn start_typed_review(app: AppHandle, state: State<'_, Arc<AppState>>, text: String) -> Result<SessionView, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Type or paste some text to render.".into());
    }
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let id = format!("typed-{generation}-{}", now_unix());
    cancel_previous_session(&state);
    if state.recording.is_recording() {
        state.recording.cancel();
    }
    let (prefs, render) = {
        let inner = state.lock();
        let prefs = resolve_preferences(&inner.prefs, &inner.overrides, None);
        drop(inner);
        let render = render_for_prefs(&state, &text, &prefs);
        (prefs, render)
    };
    let mut view = empty_view(id, generation, SessionSource::Typed);
    view.stage = SessionStage::Review;
    view.preferences = Some(prefs);
    view.original_asr = Some(text);
    view.render = Some(render);
    let active = ActiveSession {
        view: view.clone(),
        #[cfg(target_os = "macos")]
        target: None,
        mode: TriggerMode::Toggle,
        cancel: Arc::new(AtomicBool::new(false)),
        rewrite_cancel: None,
        delivery_claimed: false,
    };
    state.lock().session = Some(active);
    // Replacing a live recording/transcribing session with a Review session must clear Esc.
    schedule_escape_reconcile(&app, &state);
    emit_session(&app, &view);
    Ok(view)
}

#[tauri::command]
fn rerender_session(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    session_id: String,
    hi_script: Option<ScriptPreference>,
    kn_script: Option<ScriptPreference>,
    spoken_language: Option<SpokenLanguage>,
) -> Result<SessionView, String> {
    let s = state.inner().clone();
    let mut inner = s.lock();
    let Some(session) = inner.session.as_mut().filter(|s| s.view.id == session_id) else {
        return Err("This dictation session is no longer active.".into());
    };
    if session.view.committed || session.delivery_claimed {
        return Err("This session is already being delivered or was delivered. Start a new dictation to change its script.".into());
    }
    let Some(original) = session.view.original_asr.clone() else {
        return Err("There is no original transcript to re-render yet.".into());
    };
    let Some(mut prefs) = session.view.preferences.clone() else {
        return Err("This session has no resolved preferences.".into());
    };
    if let Some(v) = hi_script {
        prefs.hi_script = v;
    }
    if let Some(v) = kn_script {
        prefs.kn_script = v;
    }
    if let Some(v) = spoken_language {
        prefs.spoken_language = v;
    }
    // Cancel any running rewrite and invalidate its job id so a late result cannot attach.
    if let Some(token) = session.rewrite_cancel.take() {
        token.store(true, Ordering::SeqCst);
    }
    let detected_language = session.view.detected_language.clone();
    let detection_unknown = session.view.detection_unknown;
    let terms: Vec<String> = inner.glossary.terms();
    drop(inner);
    let render = render_transcript(&RenderInput {
        text: original, // immutable ASR text; distinct from rendered output
        preferences: prefs.clone(),
        metadata: RecognitionMetadata {
            detected_language,
            engine_hint: Some(prefs.spoken_language),
            detection_unknown: prefs.spoken_language == SpokenLanguage::Auto && detection_unknown,
        },
        known_names: Vec::new(),
        glossary_terms: terms,
        pack_versions: PackVersions::builtin(),
    });
    let mut inner = s.lock();
    let Some(session) = inner.session.as_mut().filter(|s| s.view.id == session_id) else {
        return Err("This dictation session is no longer active.".into());
    };
    session.view.preferences = Some(prefs);
    session.view.render = Some(render);
    session.view.rewrite = None;
    session.view.rewrite_job_id = None;
    session.view.rewrite_state = RewriteState::Idle;
    session.view.rewrite_error = None;
    session.view.error = None;
    let view = session.view.clone();
    drop(inner);
    emit_session(&app, &view);
    Ok(view)
}

#[tauri::command]
fn cancel_rewrite(app: AppHandle, state: State<'_, Arc<AppState>>, session_id: String) -> Result<SessionView, String> {
    let s = state.inner().clone();
    let mut inner = s.lock();
    let Some(session) = inner.session.as_mut().filter(|s| s.view.id == session_id) else {
        return Err("This session is no longer active.".into());
    };
    if let Some(token) = session.rewrite_cancel.take() {
        token.store(true, Ordering::SeqCst);
        session.view.rewrite_state = RewriteState::Cancelled;
        session.view.rewrite_error = Some("Rewrite cancelled. The rendered draft is still available.".into());
        session.view.rewrite_job_id = None;
    }
    let view = session.view.clone();
    drop(inner);
    emit_session(&app, &view);
    Ok(view)
}

#[tauri::command]
fn start_rewrite(app: AppHandle, state: State<'_, Arc<AppState>>, session_id: String) -> Result<SessionView, String> {
    let s = state.inner().clone();
    let generation = {
        let inner = s.lock();
        let Some(session) = inner.session.as_ref().filter(|s| s.view.id == session_id) else {
            return Err("This dictation session is no longer active.".into());
        };
        if session.view.committed {
            return Err("This session was already delivered.".into());
        }
        if session.delivery_claimed {
            return Err("This session is already being delivered.".into());
        }
        if session.view.render.as_ref().map(|r| r.status == RenderStatus::Failed).unwrap_or(true) {
            return Err("Rendering failed validation, so a rewrite is not attempted.".into());
        }
        if session.view.rewrite_state == RewriteState::Running {
            return Ok(session.view.clone());
        }
        session.view.generation
    };
    start_rewrite_task(app, s.clone(), session_id, generation);
    Ok(current_view(&s).expect("session still current"))
}

#[tauri::command]
fn cancel_session(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    session_id: Option<String>,
) -> Option<SessionView> {
    let s = state.inner().clone();
    let mut inner = s.lock();
    let Some(session) = inner.session.as_mut() else {
        drop(inner);
        schedule_escape_reconcile(&app, &s);
        s.recording.cancel();
        hide_overlay(&app);
        return None;
    };
    if let Some(expected) = session_id.as_deref() {
        if session.view.id != expected {
            return Some(session.view.clone());
        }
    }
    if session.delivery_claimed && !session.view.committed {
        // Delivery is already in flight; cancelling here would only make the UI disagree with a
        // paste that may still complete. Leave the claimed session untouched.
        return Some(session.view.clone());
    }
    // Matched a cancellable current session: clear pending work and mark cancelled under the
    // lock, then stop capture and reconcile Esc outside the lock.
    session.cancel.store(true, Ordering::SeqCst);
    if let Some(token) = session.rewrite_cancel.take() {
        token.store(true, Ordering::SeqCst);
    }
    session.view.rewrite_job_id = None;
    if session.view.rewrite_state == RewriteState::Running {
        session.view.rewrite_state = RewriteState::Cancelled;
        session.view.rewrite_error = Some("Rewrite cancelled. The rendered draft is still available.".into());
    }
    if !session.view.committed {
        session.view.stage = SessionStage::Cancelled;
    }
    let view = session.view.clone();
    drop(inner);
    schedule_escape_reconcile(&app, &s);
    s.recording.cancel();
    emit_session(&app, &view);
    hide_overlay(&app);
    Some(view)
}

fn review_text_from_session(
    session: &ActiveSession,
    choice: &str,
    accepted: &[usize],
) -> Result<(String, Option<String>), String> {
    let app_name = session.view.app_name.clone();
    let text = match choice {
        "original" => session.view.original_asr.clone().ok_or("There is no original transcript yet.")?,
        "rendered" => session
            .view
            .render
            .as_ref()
            .map(|r| r.rendered.clone())
            .ok_or("There is no rendered transcript yet.")?,
        "rewrite" => {
            let review = session
                .view
                .rewrite
                .as_ref()
                .ok_or("No completed rewrite is available. Use the rendered draft or retry the rewrite.")?;
            assemble_rewrite(review, accepted)
        }
        other => return Err(format!("Unknown text choice: {other}")),
    };
    if text.trim().is_empty() {
        return Err("The selected text is empty.".into());
    }
    Ok((text, app_name))
}

fn resolve_review_text(state: &AppState, session_id: &str, choice: &str, accepted: &[usize]) -> Result<(String, Option<String>), String> {
    let inner = state.lock();
    let session = inner
        .session
        .as_ref()
        .filter(|s| s.view.id == session_id)
        .ok_or("This session is no longer active.")?;
    review_text_from_session(session, choice, accepted)
}

/// Try to claim a session for delivery inside one critical section. Used by tests/other callers
/// that need the same lock-step check-and-set guarantee as `insert_session`.
fn claim_session_delivery(session: &mut ActiveSession) -> Result<(), String> {
    let cancelled = session.cancel.load(Ordering::SeqCst) || session.view.stage == SessionStage::Cancelled;
    try_claim_delivery(session.view.committed, session.delivery_claimed, cancelled)
        .map_err(|e| e.message().to_string())?;
    session.delivery_claimed = true;
    Ok(())
}

/// Explicit commit from the Review window. Re-verifies the original destination and pastes only
/// if it is still the same frontmost field and caret; otherwise copies and asks for ⌘V.
#[tauri::command]
fn insert_session(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    session_id: String,
    choice: String,
    accepted_hunk_ids: Option<Vec<usize>>,
) -> Result<InsertionReceipt, String> {
    let s = state.inner().clone();
    // Resolve the chosen text and claim the session in ONE critical section. A second Insert
    // request arriving before delivery finishes sees `delivery_claimed` and cannot dispatch.
    let (text, app_name, target) = {
        let mut inner = s.lock();
        let Some(session) = inner.session.as_mut().filter(|s| s.view.id == session_id) else {
            return Err("This session is no longer active.".into());
        };
        let (text, app_name) = review_text_from_session(
            session,
            &choice,
            accepted_hunk_ids.as_deref().unwrap_or(&[]),
        )?;
        claim_session_delivery(session)?;
        #[cfg(target_os = "macos")]
        let target = session.target.clone();
        #[cfg(not(target_os = "macos"))]
        let target: Option<()> = None;
        (text, app_name, target)
    };
    let receipt = execute_delivery(&s, target.as_ref(), &text);
    let delivered = receipt.pasted || receipt.copied_to_clipboard;
    let view = {
        let mut inner = s.lock();
        let Some(session) = inner.session.as_mut().filter(|s| s.view.id == session_id) else {
            return Err("This session was replaced while delivering; the delivery claim prevented any duplicate dispatch.".into());
        };
        session.view.insertion = Some(receipt.clone());
        if delivered {
            session.view.committed = true;
            session.view.stage = SessionStage::Ready;
        }
        session.view.clone()
    };
    if delivered {
        append_history(&s, &text, app_name.as_deref());
    }
    emit_session(&app, &view);
    if receipt.copied_to_clipboard && receipt.mode != ReceiptMode::ManualOnly {
        schedule_overlay_hide(app, session_id, view.generation, 4200);
    }
    Ok(receipt)
}

/// Copy the chosen draft text without closing or committing the review session.
#[tauri::command]
fn copy_session(
    state: State<'_, Arc<AppState>>,
    session_id: String,
    choice: String,
    accepted_hunk_ids: Option<Vec<usize>>,
) -> Result<InsertionReceipt, String> {
    let s = state.inner();
    let (text, _) = resolve_review_text(s, &session_id, &choice, accepted_hunk_ids.as_deref().unwrap_or(&[]))?;
    #[cfg(target_os = "macos")]
    {
        match macos::write_clipboard_text(&text) {
            Ok(_) => Ok(InsertionReceipt {
                mode: ReceiptMode::ClipboardCopy,
                pasted: false,
                copied_to_clipboard: true,
                clipboard_restored: None,
                manual_paste_required: true,
                reason: None,
                headline: "Copied".into(),
                detail: "The selected version is on your clipboard. Press ⌘V in the destination field to paste it.".into(),
            }),
            Err(e) => Err(format!("Clipboard write failed: {e}")),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        Err("Clipboard is only implemented in the macOS preview".into())
    }
}

#[tauri::command]
fn open_data_folder(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/open")
            .arg(&state.paths.root)
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("Could not open the local data folder".into())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Only implemented in the macOS preview".into())
    }
}

// ---------------------------------------------------------------------------------------------
// Bootstrap
// ---------------------------------------------------------------------------------------------

#[tauri::command]
fn bootstrap(state: State<'_, Arc<AppState>>) -> Bootstrap {
    let inner = state.lock();
    Bootstrap {
        app: AppInfo {
            name: "Afterquill".into(),
            version: hewn_core::APP_VERSION.into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            bundle_id: hewn_runtime::paths::BUNDLE_ID.into(),
            data_root: state.paths.root_display(),
        },
        preferences: inner.prefs.clone(),
        overrides: overrides_vec(&inner.overrides),
        settings: inner.settings.clone(),
        glossary: inner.glossary.clone(),
        permissions: permission_status(),
        models: models_view(&state),
        shortcut: ShortcutInfo {
            accelerator: MAIN_SHORTCUT_ACCELERATOR.into(),
            display: MAIN_SHORTCUT_DISPLAY.into(),
            hold_to_talk: true,
            cancel_key: "Esc".into(),
            registered: state.shortcut_registered.load(Ordering::SeqCst),
        },
        history: if inner.settings.save_history { inner.history.clone() } else { Vec::new() },
        download: inner.download.clone(),
        session: inner.session.as_ref().map(|s| s.view.clone()),
        events: EventNames {
            session: EVENT_SESSION.into(),
            download: EVENT_DOWNLOAD.into(),
        },
    }
}

// ---------------------------------------------------------------------------------------------
// Shortcut handlers and app setup
// ---------------------------------------------------------------------------------------------

fn on_shortcut_pressed(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let was_down = state.hotkey_down.swap(true, Ordering::SeqCst);
    if state.recording.is_recording() {
        let mode = state.lock().session.as_ref().map(|s| s.mode);
        if mode == Some(TriggerMode::Toggle) {
            stop_recording_and_transcribe(app.clone(), state);
        }
        // Hold mode: duplicate Pressed while still recording is ignored; the capture watchdog
        // recovers from a lost Released event after the bounded capture cap.
        return;
    }
    // Not recording. If `was_down` was stale (a previous Released event was lost, or capture
    // failed before recording started), this press resets the latch and starts fresh instead of
    // being swallowed forever.
    let _ = was_down;
    let _ = begin_dictation(app, &state, TriggerMode::Hold);
}

fn on_shortcut_released(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    state.hotkey_down.store(false, Ordering::SeqCst);
    let mode = state.lock().session.as_ref().map(|s| s.mode);
    if state.recording.is_recording() && mode == Some(TriggerMode::Hold) {
        stop_recording_and_transcribe(app.clone(), state);
    }
}

fn on_escape(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let active = {
        let inner = state.lock();
        inner.session.as_ref().map(|s| (s.view.id.clone(), s.view.stage))
    };
    let Some((id, stage)) = active else {
        schedule_escape_reconcile(app, &state);
        state.recording.cancel();
        hide_overlay(app);
        return;
    };
    if matches!(stage, SessionStage::Recording | SessionStage::Transcribing) {
        // Esc remains registered while transcribing so a slow local transcription can be
        // cancelled; setting the session cancel token kills the worker and late results are ignored.
        state.recording.cancel();
        let updated = {
            let mut inner = state.lock();
            if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id) {
                session.cancel.store(true, Ordering::SeqCst);
                if let Some(token) = session.rewrite_cancel.take() {
                    token.store(true, Ordering::SeqCst);
                }
                session.view.rewrite_job_id = None;
                session.view.stage = SessionStage::Cancelled;
                session.view.error = None;
                Some(session.view.clone())
            } else {
                None
            }
        };
        // Derived state now sees Cancelled/cancelled -> deferred unregister on the main thread.
        schedule_escape_reconcile(app, &state);
        if let Some(view) = updated {
            emit_session(app, &view);
            schedule_overlay_hide(app.clone(), id, view.generation, 700);
        } else {
            hide_overlay(app);
        }
    } else {
        // Stale Escape registration outside capture/transcription: never intercept Esc in apps
        // or in Review; just remove the global shortcut and hide any leftover overlay.
        schedule_escape_reconcile(app, &state);
        hide_overlay(app);
    }
}

fn build_state(paths: HewnPaths) -> Result<Arc<AppState>, String> {
    paths.ensure().map_err(|e| format!("cannot create local data folder: {e}"))?;
    // Remove any temporary prompt/audio files left by an earlier crash or forced termination.
    // No capture or worker job is active yet at startup.
    let _ = cleanup_stale_files(&paths.tmp_dir());
    let prefs = load_preferences(&paths).unwrap_or_default();
    let overrides = load_overrides(&paths).unwrap_or_default();
    let mut settings = load_app_settings(&paths).unwrap_or_default();
    // The desktop currently has one fixed hold-to-talk shortcut per platform.
    settings.shortcut = MAIN_SHORTCUT_ACCELERATOR.into();
    let glossary = load_glossary(&paths).unwrap_or_default();
    let history = if settings.save_history {
        load_history(&paths, true).unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(Arc::new(AppState {
        paths,
        inner: Mutex::new(Inner {
            prefs,
            overrides,
            settings,
            glossary,
            session: None,
            download: None,
            download_cancel: None,
            history,
        }),
        recording: RecordingController::new(),
        generation: AtomicU64::new(0),
        job_counter: AtomicU64::new(0),
        hotkey_down: AtomicBool::new(false),
        shortcut_registered: AtomicBool::new(false),
        escape_request_seq: AtomicU64::new(0),
        escape_applied_seq: AtomicU64::new(0),
        escape_applied: AtomicBool::new(false),
    }))
}

#[cfg(target_os = "macos")]
fn register_option_shortcut(app: &AppHandle, request_access: bool) -> bool {
    let handle = app.clone();
    let registered = macos::start_option_shortcut(request_access, move |action| {
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            let state = app.state::<Arc<AppState>>();
            match action {
                macos::OptionAction::Press if !state.recording.is_recording() => on_shortcut_pressed(&app),
                macos::OptionAction::Release if state.hotkey_down.load(Ordering::SeqCst) => on_shortcut_released(&app),
                macos::OptionAction::Cancel if state.hotkey_down.swap(false, Ordering::SeqCst) => on_escape(&app),
                _ => {}
            }
        });
    });
    app.state::<Arc<AppState>>().shortcut_registered.store(registered, Ordering::SeqCst);
    registered
}

#[tauri::command]
async fn enable_option_shortcut(app: AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let _ = sender.send(register_option_shortcut(&handle, true));
        }).map_err(|e| e.to_string())?;
        receiver.await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(false)
    }
}

pub fn run() {
    let paths = HewnPaths::default_paths();
    let app_state = build_state(paths).expect("initialise Afterquill local state");
    #[cfg(not(target_os = "macos"))]
    let state_for_setup = app_state.clone();

    #[cfg(not(target_os = "macos"))]
    let main_shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
    let escape_shortcut = Shortcut::new(None, Code::Escape);

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    #[cfg(not(target_os = "macos"))]
                    if shortcut == &main_shortcut {
                        match event.state() {
                            ShortcutState::Pressed => {
                                on_shortcut_pressed(app);
                            }
                            ShortcutState::Released => {
                                on_shortcut_released(app);
                            }
                        }
                        return;
                    }
                    if shortcut == &escape_shortcut {
                        if event.state() == ShortcutState::Pressed {
                            on_escape(app);
                        }
                    }
                })
                .build(),
        )
        .manage(app_state.clone())
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            refresh_permissions,
            enable_option_shortcut,
            request_accessibility,
            request_microphone,
            open_privacy_pane,
            open_privacy_for_app,
            set_preferences,
            set_app_override_cmd,
            reset_app_override_cmd,
            update_app_settings,
            list_history,
            clear_history,
            add_glossary_term,
            remove_glossary_term,
            import_glossary,
            export_glossary,
            list_models,
            start_download,
            cancel_download,
            get_download,
            remove_model_cmd,
            verify_model_cmd,
            rollback_model_cmd,
            import_model_cmd,
            start_dictation,
            stop_dictation,
            get_session,
            get_audio_level,
            render_text,
            start_typed_review,
            rerender_session,
            start_rewrite,
            cancel_rewrite,
            cancel_session,
            insert_session,
            copy_session,
            open_data_folder,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            register_option_shortcut(&handle, false);
            #[cfg(not(target_os = "macos"))]
            {
                let registered = handle.global_shortcut().register(main_shortcut).is_ok();
                state_for_setup.shortcut_registered.store(registered, Ordering::SeqCst);
            }

            // Hidden, non-activating overlay window. It is shown with orderFrontRegardless and
            // ignores mouse events, so it never becomes key or steals the destination focus.
            if app.get_webview_window("overlay").is_none() {
                let overlay = WebviewWindowBuilder::new(
                    app,
                    "overlay",
                    WebviewUrl::App("index.html?window=overlay".into()),
                )
                .title("Afterquill")
                .inner_size(452.0, 120.0)
                .decorations(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .focused(false)
                .visible(false)
                .shadow(true)
                .build()?;
                let _ = overlay.set_ignore_cursor_events(true);
            }

            // Closing the main window hides it so the tray and shortcut keep working.
            if let Some(main) = app.get_webview_window("main") {
                let main_clone = main.clone();
                main.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = main_clone.hide();
                    }
                });
            }

            // Tray menu: open, start/stop dictation, quit.
            let open_item = MenuItemBuilder::with_id("open", "Open Afterquill").build(app)?;
            let dictate_item = MenuItemBuilder::with_id("dictate", format!("Start dictation  {MAIN_SHORTCUT_DISPLAY}")).build(app)?;
            let separator = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItemBuilder::with_id("quit", "Quit Afterquill").build(app)?;
            let menu = MenuBuilder::new(app)
                .items(&[&open_item, &dictate_item, &separator, &quit_item])
                .build()?;
            let mut tray = TrayIconBuilder::with_id("hewn-tray")
                .tooltip("Afterquill — local-first dictation")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_main_window(app),
                    "dictate" => {
                        let state = app.state::<Arc<AppState>>().inner().clone();
                        if state.recording.is_recording() {
                            stop_recording_and_transcribe(app.clone(), state);
                        } else {
                            let _ = begin_dictation(app, &state, TriggerMode::Toggle);
                        }
                    }
                    "quit" => {
                        let state = app.state::<Arc<AppState>>().inner().clone();
                        state.recording.cancel();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_main_window(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            let _ = tray.build(app)?;
            Ok(())
        });

    builder
        .run(tauri::generate_context!())
        .expect("error while running Afterquill");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    fn test_session() -> ActiveSession {
        ActiveSession {
            view: empty_view("test-session".into(), 1, SessionSource::Typed),
            #[cfg(target_os = "macos")]
            target: None,
            mode: TriggerMode::Toggle,
            cancel: Arc::new(AtomicBool::new(false)),
            rewrite_cancel: None,
            delivery_claimed: false,
        }
    }

    #[test]
    fn session_claim_allows_one_delivery_and_never_releases_on_failure() {
        let session = Arc::new(Mutex::new(test_session()));
        let barrier = Arc::new(Barrier::new(12));
        let mut handles = Vec::new();
        for _ in 0..12 {
            let session = session.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let mut guard = session.lock().unwrap_or_else(|p| p.into_inner());
                claim_session_delivery(&mut guard).is_ok()
            }));
        }
        let winners = handles.into_iter().map(|h| h.join().unwrap()).filter(|won| *won).count();
        assert_eq!(winners, 1, "concurrent Insert/delivery attempts must dispatch at most once");
        {
            let mut guard = session.lock().unwrap();
            assert!(guard.delivery_claimed);
            // Even if the one attempt could not confirm delivery, the claim stays held so no
            // automatic second dispatch happens.
            let second = claim_session_delivery(&mut guard).unwrap_err();
            assert!(second.contains("already being delivered"), "{second}");
            guard.view.committed = true;
            let third = claim_session_delivery(&mut guard).unwrap_err();
            assert!(third.contains("already delivered"), "{third}");
        }

        let mut cancelled = test_session();
        cancelled.cancel.store(true, Ordering::SeqCst);
        assert!(claim_session_delivery(&mut cancelled).unwrap_err().contains("cancelled"));
        let mut cancelled = test_session();
        cancelled.view.stage = SessionStage::Cancelled;
        assert!(claim_session_delivery(&mut cancelled).unwrap_err().contains("cancelled"));
    }

    #[test]
    fn escape_registration_is_derived_from_live_session_state_not_caller_flags() {
        let cases = [
            (SessionStage::Recording, false, true),
            (SessionStage::Transcribing, false, true),
            (SessionStage::Recording, true, false),
            (SessionStage::Transcribing, true, false),
            (SessionStage::Rendering, false, false),
            (SessionStage::Inserting, false, false),
            (SessionStage::Review, false, false),
            (SessionStage::Ready, false, false),
            (SessionStage::Error, false, false),
            (SessionStage::Cancelled, false, false),
        ];
        for (stage, cancelled, expected) in cases {
            assert_eq!(
                escape_needed_for_session(Some(stage), cancelled),
                expected,
                "stage {stage:?}, cancelled {cancelled}"
            );
        }
        assert!(!escape_needed_for_session(None, false));

        // Also exercise the state-reading helper with real ActiveSessions.
        let root = std::env::temp_dir().join(format!(
            "hewn-escape-state-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let state = build_state(HewnPaths::new(root.clone())).expect("state");
        assert!(!escape_needed_now(&state), "no session -> Esc unregistered");
        for (stage, cancelled, expected) in cases {
            let mut session = test_session();
            session.view.stage = stage;
            session.cancel = Arc::new(AtomicBool::new(cancelled));
            state.lock().session = Some(session);
            assert_eq!(escape_needed_now(&state), expected, "state stage {stage:?}, cancelled {cancelled}");
        }
        state.lock().session = None;
        assert!(!escape_needed_now(&state));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn download_slot_is_exclusive_serialized_and_identity_checked() {
        let token_a = Arc::new(AtomicBool::new(false));
        let token_b = Arc::new(AtomicBool::new(false));
        let token_other = Arc::new(AtomicBool::new(false));
        let slot = Arc::new(Mutex::new(None::<Arc<AtomicBool>>));
        let barrier = Arc::new(Barrier::new(10));
        let mut handles = Vec::new();
        for i in 0..10 {
            let slot = slot.clone();
            let barrier = barrier.clone();
            let token = if i % 2 == 0 { token_a.clone() } else { token_b.clone() };
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
                if try_claim_download_slot(&mut guard, &token) {
                    Some(if i % 2 == 0 { "a" } else { "b" })
                } else {
                    None
                }
            }));
        }
        let winners: Vec<&str> = handles.into_iter().filter_map(|h| h.join().unwrap()).collect();
        assert_eq!(winners.len(), 1, "only one concurrent start_download may claim the slot");
        let held = winners[0];
        let held_token = if held == "a" { token_a.clone() } else { token_b.clone() };
        let other_token = if held == "a" { token_b.clone() } else { token_a.clone() };

        // A different owner/token cannot release the active slot.
        let mut guard = slot.lock().unwrap();
        assert!(!release_download_slot(&mut guard, &other_token));
        assert!(!release_download_slot(&mut guard, &token_other));
        assert!(guard.is_some());
        // The owner releases once; the slot is then free for the next download.
        assert!(release_download_slot(&mut guard, &held_token));
        assert!(guard.is_none());
        assert!(try_claim_download_slot(&mut guard, &other_token));
        assert!(release_download_slot(&mut guard, &other_token));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn clipboard_copy_receipt_attempts_write_once_and_never_retries_after_failure() {
        use std::cell::Cell;
        let attempts = Cell::new(0);
        let failed = clipboard_copy_receipt_with(
            FallbackReason::TargetChanged,
            "transcript",
            |text| {
                assert_eq!(text, "transcript");
                attempts.set(attempts.get() + 1);
                Err("simulated pasteboard write failure".into())
            },
        );
        assert_eq!(attempts.get(), 1, "a failed clipboard write must not be retried (would clear again)");
        assert_eq!(failed.mode, ReceiptMode::ManualOnly);
        assert!(!failed.copied_to_clipboard);
        assert!(!failed.pasted);
        assert_eq!(failed.reason, Some(FallbackReason::ClipboardUnavailable));
        assert!(failed.detail.contains("did not retry"), "detail: {}", failed.detail);

        let attempts = Cell::new(0);
        let ok = clipboard_copy_receipt_with(
            FallbackReason::TargetChanged,
            "transcript",
            |_| {
                attempts.set(attempts.get() + 1);
                Ok(11)
            },
        );
        assert_eq!(attempts.get(), 1);
        assert_eq!(ok.mode, ReceiptMode::ClipboardCopy);
        assert!(ok.copied_to_clipboard);
        assert_eq!(ok.clipboard_restored, None);
    }

    #[test]
    fn legacy_preference_setters_preserve_stored_output_mode() {
        use hewn_core::lang::OutputMode;

        let mut incoming = GlobalPreferences::default();
        incoming.spoken_language = SpokenLanguage::Fr;
        let mut stored = GlobalPreferences::default();
        stored.output_mode = Some(OutputMode::TranslateToEnglish);
        let merged = merge_stored_global_output_mode(incoming, Some(&stored));
        assert_eq!(merged.output_mode, Some(OutputMode::TranslateToEnglish));
        assert_eq!(merged.spoken_language, SpokenLanguage::Fr);

        let mut explicit = GlobalPreferences::default();
        explicit.output_mode = Some(OutputMode::Plain);
        assert_eq!(
            merge_stored_global_output_mode(explicit, Some(&stored)).output_mode,
            Some(OutputMode::Plain)
        );

        let existing = AppOverride {
            app_id: "com.apple.Notes".into(),
            app_name: None,
            values: PreferenceOverride {
                output_mode: Some(OutputMode::Hinglish),
                ..Default::default()
            },
        };
        let legacy_values = PreferenceOverride {
            spoken_language: Some(SpokenLanguage::En),
            ..Default::default()
        };
        let merged = merge_stored_override_output_mode(legacy_values, Some(&existing));
        assert_eq!(merged.output_mode, Some(OutputMode::Hinglish));
        assert_eq!(merged.spoken_language, Some(SpokenLanguage::En));
    }

    #[test]
    fn review_text_choices_cover_original_rendered_and_accepted_rewrite_hunks() {
        // Exercise review_text_from_session without a window by constructing a session view with
        // a rendered draft and a rewrite review fixture.
        let mut session = test_session();
        session.view.original_asr = Some("original text".into());
        session.view.render = Some(RenderResult {
            original: "original text".into(),
            rendered: "Rendered text with 10:30.".into(),
            status: RenderStatus::Rendered,
            mappings: vec![],
            warnings: vec![],
            errors: vec![],
            preferences: Default::default(),
            pack_versions: PackVersions::builtin(),
            lexicon_versions: hewn_core::render::LexiconVersions::builtin(),
            automatic_insert_allowed: true,
            fallback_available: true,
        });
        let prefs = ResolvedPreferences::default();
        session.view.rewrite = Some(validate_rewrite(
            "Rendered text with 10:30.",
            "Rendered text with 10.30.",
            &prefs,
            &[],
        ));
        assert_eq!(review_text_from_session(&session, "original", &[]).unwrap().0, "original text");
        assert_eq!(review_text_from_session(&session, "rendered", &[]).unwrap().0, "Rendered text with 10:30.");
        // Accepting no hunks keeps the rendered draft; accepting all applies the rewrite.
        assert_eq!(review_text_from_session(&session, "rewrite", &[]).unwrap().0, "Rendered text with 10:30.");
        let review = session.view.rewrite.as_ref().unwrap();
        let ids: Vec<usize> = review.hunks.iter().map(|h| h.id).collect();
        assert_eq!(review_text_from_session(&session, "rewrite", &ids).unwrap().0, "Rendered text with 10.30.");
        assert!(review_text_from_session(&session, "unknown", &[]).is_err());
    }
}
