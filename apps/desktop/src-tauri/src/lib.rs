//! Afterquill desktop shell (macOS, Windows, and Linux). The Tauri layer wires typed local
//! commands to the offline renderer, local model store, OS-isolated worker processes, warm speech
//! helper, quiet 64x26 indicator, and per-platform input/clipboard adapters.

mod capture;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(target_os = "windows")]
mod windows_platform;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use capture::{write_wav_16k, RecordingController};
use hewn_core::diff::{assemble_rewrite, validate_rewrite, RewriteReview};
use hewn_core::gesture::{
    can_begin_capture, dictation_indicator_visible, escape_should_cancel_capture,
    shortcut_gesture_events_allowed, DictationGesture, DictationGestureEffect,
    DictationGestureEvent,
};
use hewn_core::glossary::Glossary;
use hewn_core::insertion::{
    confirmed_paste_clipboard_flags, decide_delivery_route, effective_output_mode,
    expected_text_after_paste, plan_insertion, try_claim_delivery,
    unconfirmed_paste_clipboard_flags, warnings_require_review, DeliveryRoute, FallbackReason,
    FocusChange, InsertionContext, InsertionPlan,
};
use hewn_core::lang::{OutputMode, ScriptPreference, SpokenLanguage};
use hewn_core::packs::{ModelEntry, ModelKind, VerifiedCatalog};
use hewn_core::prefs::{
    resolve_preferences, AccentPreference, AppOverride, AppOverrideMap, AppSettings,
    GlobalPreferences, HistoryRetention, PreferenceOverride, ResolvedPreferences, ThemePreference,
};
use hewn_core::render::{
    baseline_mappings, render_transcript, speech_quality_warnings, LexiconVersions, PackVersions,
    RecognitionMetadata, RenderInput, RenderResult, RenderStatus, RenderWarning, RenderWarningCode,
};
use hewn_core::rewrite::{build_rewrite_prompt, REWRITE_DEADLINE_MS};
use hewn_runtime::catalog::embedded_catalog;
use hewn_runtime::dictation::{transcribe_dictation, DictationOutput, DictationWorkers};
use hewn_runtime::download::{
    fetch_catalog_model, DownloadProgress, DownloadService, DownloadState,
};
use hewn_runtime::latency::{append_latency_record, clear_latency_log, LatencyRecord};
use hewn_runtime::models::{
    active_model_for, check_entry_compatibility, import_model, list_installed, load_installed,
    model_files_present, remove_model, rollback_model, speech_model_for, supports_english_translation, verify_model,
    InstalledModel, ENGLISH_TRANSLATION_MODEL_ID,
};
use hewn_runtime::paths::HewnPaths;
use hewn_runtime::speech_helper::{
    WarmSpeechManager, HELPER_BIN, HELPER_IDLE_TIMEOUT, HELPER_PREPARE_TIMEOUT,
};
use hewn_runtime::store::{
    append_history_entry, delete_history, delete_history_entry_report, load_app_settings,
    load_glossary, load_history_with_settings_report, load_overrides, load_preferences, now_unix,
    prune_history_by_retention, save_app_settings, save_glossary, save_overrides,
    save_preferences, set_app_override, HistoryEntry,
};
use hewn_runtime::temp::{cleanup_stale_files, TempGuard};
use hewn_runtime::workers::{
    desktop_worker_status, discover_desktop_llama, discover_desktop_worker, rewrite_with_llama,
    sandbox_backend_name, SpeechTask, WorkerError, WorkerStatus, WHISPER_BIN,
};
use serde::{Deserialize, Serialize};
use tauri::menu::{MenuBuilder, MenuItem, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_global_shortcut::Modifiers;

#[cfg(target_os = "macos")]
use macos::CapturedTarget;
#[cfg(all(unix, not(target_os = "macos")))]
use linux::CapturedTarget;
#[cfg(target_os = "windows")]
use windows_platform::CapturedTarget;

const EVENT_SESSION: &str = "hewn://session";
const EVENT_DOWNLOAD: &str = "hewn://download";
const EVENT_APPEARANCE: &str = "hewn://appearance";
const EVENT_HISTORY: &str = "hewn://history";
#[cfg(target_os = "macos")]
const MAIN_SHORTCUT_DISPLAY: &str = "⌥ Option";
#[cfg(target_os = "macos")]
const MAIN_SHORTCUT_ACCELERATOR: &str = "Option";
#[cfg(target_os = "macos")]
const PASTE_KEY_LABEL: &str = "⌘V";
#[cfg(not(target_os = "macos"))]
const MAIN_SHORTCUT_DISPLAY: &str = "Ctrl+Shift+Space";
#[cfg(not(target_os = "macos"))]
const MAIN_SHORTCUT_ACCELERATOR: &str = "Control+Shift+Space";
#[cfg(not(target_os = "macos"))]
const PASTE_KEY_LABEL: &str = "Ctrl+V";

#[cfg(all(unix, not(target_os = "macos")))]
pub fn linux_send_toggle() -> bool {
    linux::send_toggle_to_running_instance()
}

static STARTUP_TOGGLE_PENDING: AtomicBool = AtomicBool::new(false);

pub fn request_startup_toggle() {
    STARTUP_TOGGLE_PENDING.store(true, Ordering::SeqCst);
}

fn take_startup_toggle() -> bool {
    STARTUP_TOGGLE_PENDING.swap(false, Ordering::SeqCst)
}

fn clipboard_manual_only_receipt(err: &str) -> InsertionReceipt {
    InsertionReceipt {
        mode: ReceiptMode::ManualOnly,
        outcome: "manualOnly".into(),
        pasted: false,
        copied_to_clipboard: false,
        clipboard_restored: None,
        manual_paste_required: true,
        reason: Some(FallbackReason::ClipboardUnavailable),
        headline: "Clipboard unavailable".into(),
        detail: format!(
            "Afterquill could not write the transcript to the clipboard ({err}) and did not retry. Copy it from Dictation or Review."
        ),
    }
}

fn copy_once_receipt<F>(
    reason: FallbackReason,
    detail_extra: Option<&str>,
    write_once: F,
) -> (InsertionReceipt, bool, Option<Instant>)
where
    F: FnOnce() -> Result<(), String>,
{
    match write_once() {
        Ok(()) => {
            let extra = detail_extra.unwrap_or(reason.message());
            (
                InsertionReceipt {
                    mode: ReceiptMode::ClipboardCopy,
                    outcome: "copied".into(),
                    pasted: false,
                    copied_to_clipboard: true,
                    clipboard_restored: None,
                    manual_paste_required: true,
                    reason: Some(reason),
                    headline: format!("Copied — press {PASTE_KEY_LABEL} to paste"),
                    detail: format!(
                        "{extra} The transcript is on your clipboard; press {PASTE_KEY_LABEL} in your target field."
                    ),
                },
                false,
                Some(Instant::now()),
            )
        }
        Err(e) => (clipboard_manual_only_receipt(&e), false, None),
    }
}

/// Fail-closed gate used on Linux X11 and Windows before dispatching a synthetic Ctrl+V.
fn delivery_allows_synthetic_paste(
    change: FocusChange,
    secure_now: bool,
    accessible: bool,
    verifiable_field: bool,
) -> bool {
    change == FocusChange::Same && !secure_now && accessible && verifiable_field
}

/// Single-attempt clipboard write + verification runner shared by Linux and Windows so a failed
/// clipboard write never triggers a second destructive write.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn try_clipboard_once_before_paste<W, T>(
    write_once: W,
) -> Result<T, (InsertionReceipt, bool, Option<Instant>)>
where
    W: FnOnce() -> Result<T, String>,
{
    write_once().map_err(|e| (clipboard_manual_only_receipt(&e), false, None))
}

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
    HandsFree,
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
    #[serde(default)]
    pub outcome: String,
    pub pasted: bool,
    pub copied_to_clipboard: bool,
    pub clipboard_restored: Option<bool>,
    pub manual_paste_required: bool,
    pub reason: Option<FallbackReason>,
    pub headline: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStateResponse {
    pub revision: u64,
    pub entries: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceEvent {
    pub theme: ThemePreference,
    pub accent: AccentPreference,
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
    /// Speech task snapshot captured when recording started (`transcribe` or `translateToEnglish`).
    #[serde(default)]
    pub task: Option<SpeechTask>,
    /// What was said, when `original_asr` is a translation made from that text.
    #[serde(default)]
    pub source_text: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLevel {
    pub level: f32,
    pub delayed_level: f32,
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
    pub session_type: String,
    pub clipboard_tool: String,
    pub sandbox_backend: String,
    pub focus_verification: String,
    pub input_monitoring_required: bool,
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
    pub appearance: String,
    pub history: String,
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
    pub accent: Option<AccentPreference>,
    #[serde(default)]
    pub onboarding_complete: Option<bool>,
    #[serde(default)]
    pub rewrite_enabled: Option<bool>,
    #[serde(default)]
    pub save_history: Option<bool>,
    #[serde(default)]
    pub history_retention: Option<HistoryRetention>,
    #[serde(default)]
    pub warm_speech_helper: Option<bool>,
    #[serde(default)]
    pub latency_diagnostics: Option<bool>,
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
    target: Option<CapturedTarget>,
    mode: TriggerMode,
    task: SpeechTask,
    output_mode: OutputMode,
    cancel: Arc<AtomicBool>,
    rewrite_cancel: Option<Arc<AtomicBool>>,
    /// Claimed atomically before any delivery dispatch (auto-insert or explicit Insert). Once
    /// true it is never cleared, so a session cannot paste/copy twice even on uncertain outcome
    /// or concurrent requests.
    delivery_claimed: bool,
    release_at: Option<Instant>,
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
    speech_helper: WarmSpeechManager,
    /// Set on quit, so that quitting does not wait for a model that is still loading.
    helper_prepare_cancel: AtomicBool,
    gesture: Mutex<DictationGesture>,
    history_lock: Mutex<()>,
    history_epoch: AtomicU64,
    history_revision: AtomicU64,
    recorded_history_session: Mutex<Option<String>>,
    pipeline_busy: AtomicBool,
    shortcut_epoch: Instant,
    indicator_visible: AtomicBool,
    tray_dictate_item: Mutex<Option<MenuItem<tauri::Wry>>>,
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

    fn now_ms(&self) -> u64 {
        self.shortcut_epoch.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    fn is_pipeline_busy(&self) -> bool {
        if self.pipeline_busy.load(Ordering::SeqCst) {
            return true;
        }
        matches!(
            self.lock().session.as_ref().map(|s| s.view.stage),
            Some(SessionStage::Transcribing | SessionStage::Rendering | SessionStage::Inserting)
        )
    }
}

fn emit_session(app: &AppHandle, view: &SessionView) {
    let _ = app.emit(EVENT_SESSION, view);
}

fn emit_download(app: &AppHandle, view: &DownloadView) {
    let _ = app.emit(EVENT_DOWNLOAD, view);
}

fn emit_appearance(app: &AppHandle, theme: ThemePreference, accent: AccentPreference) {
    let _ = app.emit(EVENT_APPEARANCE, AppearanceEvent { theme, accent });
}

fn emit_history(app: &AppHandle, state: &AppState, entries: Vec<HistoryEntry>) {
    let revision = state.history_revision.load(Ordering::SeqCst);
    let _ = app.emit(EVENT_HISTORY, HistoryStateResponse { revision, entries });
}

fn update_tray_state(app: &AppHandle, state: &AppState, recording: bool, hands_free: bool) {
    if let Ok(guard) = state.tray_dictate_item.lock() {
        if let Some(item) = guard.as_ref() {
            let label = if recording {
                if hands_free {
                    "Stop Hands-Free Dictation".to_string()
                } else {
                    "Stop Dictation & Transcribe".to_string()
                }
            } else {
                format!("Start Dictation  {MAIN_SHORTCUT_DISPLAY}")
            };
            let _ = item.set_text(label);
        }
    }
    if let Some(tray) = app.tray_by_id("hewn-tray") {
        let tooltip = if recording {
            if hands_free {
                "Afterquill — Recording hands-free"
            } else {
                "Afterquill — Recording"
            }
        } else {
            "Afterquill — Local-first dictation"
        };
        let _ = tray.set_tooltip(Some(tooltip));
    }
}

fn refresh_indicator_and_tray(app: &AppHandle, state: &AppState) {
    let active_capture = state.recording.is_recording()
        && state
            .lock()
            .session
            .as_ref()
            .is_some_and(|s| s.view.stage == SessionStage::Recording);
    let (visible, hands_free) = {
        let g = state.gesture.lock().unwrap_or_else(|p| p.into_inner());
        (dictation_indicator_visible(active_capture, &g), g.is_hands_free())
    };
    let prev = state.indicator_visible.swap(visible, Ordering::SeqCst);
    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if prev != visible {
            if visible {
                show_overlay(&app_main);
            } else {
                hide_overlay(&app_main);
            }
        }
        let state_main = app_main.state::<Arc<AppState>>();
        update_tray_state(&app_main, state_main.inner(), active_capture, active_capture && hands_free);
    });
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
        session_type: "macos".into(),
        clipboard_tool: "nspasteboard".into(),
        sandbox_backend: sandbox_backend_name().into(),
        focus_verification: "ax".into(),
        input_monitoring_required: true,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn permission_status() -> PermissionStatus {
    let mic_ok = linux::microphone_available();
    let session = linux::display_session();
    let direct_paste = linux::direct_paste_supported();
    PermissionStatus {
        microphone: if mic_ok { "authorized" } else { "unavailable" }.into(),
        microphone_authorized: mic_ok,
        accessibility_trusted: direct_paste,
        direct_paste_supported: direct_paste,
        session_type: session.as_str().into(),
        clipboard_tool: linux::clipboard_tool_name().into(),
        sandbox_backend: sandbox_backend_name().into(),
        focus_verification: if session == linux::DisplaySession::X11 {
            "x11-atspi2".into()
        } else {
            "clipboard-only".into()
        },
        input_monitoring_required: false,
    }
}

#[cfg(target_os = "windows")]
fn permission_status() -> PermissionStatus {
    let mic_ok = windows_platform::microphone_available();
    PermissionStatus {
        microphone: if mic_ok { "authorized" } else { "unavailable" }.into(),
        microphone_authorized: mic_ok,
        accessibility_trusted: true,
        direct_paste_supported: true,
        session_type: "windows".into(),
        clipboard_tool: "win32-clipboard".into(),
        sandbox_backend: sandbox_backend_name().into(),
        focus_verification: "win32-uia".into(),
        input_monitoring_required: false,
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
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::open_privacy_pane(&pane)
    }
    #[cfg(target_os = "windows")]
    {
        windows_platform::open_privacy_pane(&pane)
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
    clear_output_mode: Option<bool>,
) -> Result<Vec<AppOverride>, String> {
    // Preserve an explicit per-app outputMode saved by the native macOS app when the legacy
    // UI sends only spokenLanguage / script fields. Reset or explicit clear removes it.
    let existing = load_overrides(&state.paths).ok();
    let values = if clear_output_mode == Some(true) {
        values
    } else {
        merge_stored_override_output_mode(
            values,
            existing.as_ref().and_then(|map| map.get(app_id.trim())),
        )
    };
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
    active_model_for(&state.paths, ModelKind::Rewrite).filter(|m| model_files_present(&state.paths, m))
}

fn speech_ready(state: &AppState, language: SpokenLanguage, task: SpeechTask) -> Option<InstalledModel> {
    speech_model_for(&state.paths, language, task).filter(|m| model_files_present(&state.paths, m))
}

fn lock_history(state: &AppState) -> Result<MutexGuard<'_, ()>, String> {
    state
        .history_lock
        .lock()
        .map_err(|_| "local history is unavailable (lock poisoned)".to_string())
}

fn bump_history_revision(state: &AppState) -> u64 {
    state.history_revision.fetch_add(1, Ordering::SeqCst) + 1
}

#[tauri::command]
fn update_app_settings(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    patch: SettingsPatch,
) -> Result<AppSettings, String> {
    if patch.rewrite_enabled == Some(true) {
        if rewrite_ready(&state).is_none() {
            return Err("Download a local rewrite model before turning on rewrite previews.".into());
        }
        if discover_desktop_llama().is_none() {
            return Err("The local llama.cpp completion worker is not available, so rewrite previews stay off. Dictation-only still works.".into());
        }
    }
    let history_touches = patch.save_history.is_some() || patch.history_retention.is_some();
    let _history_guard = if history_touches {
        Some(lock_history(&state)?)
    } else {
        None
    };

    let (settings, updated_history, release_helper, appearance_changed) = {
        let mut inner = state.lock();
        let mut settings = inner.settings.clone();
        let mut appearance_changed = false;
        let prev_save = settings.save_history;
        let prev_retention = settings.history_retention;
        if let Some(theme) = patch.theme {
            settings.theme = theme;
            appearance_changed = true;
        }
        if let Some(accent) = patch.accent {
            settings.accent = accent;
            appearance_changed = true;
        }
        if let Some(v) = patch.onboarding_complete {
            settings.onboarding_complete = v;
        }
        if let Some(v) = patch.rewrite_enabled {
            settings.rewrite_enabled = v;
        }
        if let Some(v) = patch.save_history {
            settings.save_history = v;
            // New opt-ins default to 7-day retention; existing/explicit KeepAll stays untouched.
            if v && settings.history_retention.is_none() && patch.history_retention.is_none() {
                settings.history_retention = Some(HistoryRetention::SevenDays);
            }
        }
        if let Some(retention) = patch.history_retention {
            settings.history_retention = Some(retention);
        }
        let mut release_helper = false;
        if let Some(v) = patch.warm_speech_helper {
            if settings.warm_speech_helper && !v {
                release_helper = true;
            }
            settings.warm_speech_helper = v;
        }
        if let Some(v) = patch.latency_diagnostics {
            settings.latency_diagnostics = v;
        }
        if history_touches && !settings.save_history && prev_save {
            delete_history(&state.paths).map_err(|e| e.to_string())?;
        }
        save_app_settings(&state.paths, &settings).map_err(|e| e.to_string())?;
        let mut updated_history: Option<Vec<HistoryEntry>> = None;
        if history_touches {
            state.history_epoch.fetch_add(1, Ordering::SeqCst);
            if !settings.save_history {
                inner.history.clear();
                updated_history = Some(Vec::new());
            } else {
                let _ = prune_history_by_retention(&state.paths, &settings, now_unix());
                let (entries, _) = load_history_with_settings_report(&state.paths, &settings, now_unix())
                    .map_err(|e| e.to_string())?;
                inner.history = entries.clone();
                updated_history = Some(entries);
            }
            if prev_save != settings.save_history || prev_retention != settings.history_retention {
                bump_history_revision(&state);
            }
        }
        inner.settings = settings.clone();
        (settings, updated_history, release_helper, appearance_changed)
    };
    drop(_history_guard);

    if release_helper {
        state.speech_helper.release_in_background();
    }
    if appearance_changed {
        emit_appearance(&app, settings.theme, settings.accent);
    }
    if let Some(entries) = updated_history {
        emit_history(&app, &state, entries);
    }
    Ok(settings)
}

#[tauri::command]
fn get_history_state(state: State<'_, Arc<AppState>>) -> Result<HistoryStateResponse, String> {
    let _guard = lock_history(&state)?;
    let settings = state.lock().settings.clone();
    if !settings.save_history {
        return Ok(HistoryStateResponse {
            revision: state.history_revision.load(Ordering::SeqCst),
            entries: Vec::new(),
        });
    }
    let (entries, changed) =
        load_history_with_settings_report(&state.paths, &settings, now_unix())
            .map_err(|e| e.to_string())?;
    state.lock().history = entries.clone();
    let revision = if changed {
        bump_history_revision(&state)
    } else {
        state.history_revision.load(Ordering::SeqCst)
    };
    Ok(HistoryStateResponse { revision, entries })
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
fn delete_history_entry_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<HistoryStateResponse, String> {
    let _guard = lock_history(&state)?;
    let (entries, changed) =
        delete_history_entry_report(&state.paths, &id).map_err(|e| e.to_string())?;
    state.lock().history = entries.clone();
    let revision = if changed {
        bump_history_revision(&state)
    } else {
        state.history_revision.load(Ordering::SeqCst)
    };
    let response = HistoryStateResponse { revision, entries: entries.clone() };
    emit_history(&app, &state, entries);
    Ok(response)
}

#[tauri::command]
fn clear_history(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let _guard = lock_history(&state)?;
    state.history_epoch.fetch_add(1, Ordering::SeqCst);
    delete_history(&state.paths).map_err(|e| e.to_string())?;
    state.lock().history.clear();
    bump_history_revision(&state);
    emit_history(&app, &state, Vec::new());
    Ok(())
}

#[tauri::command]
fn clear_latency_log_cmd(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    clear_latency_log(&state.paths).map_err(|e| e.to_string())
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
        s.speech_helper.release();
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
        s.speech_helper.release();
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
        s.speech_helper.release();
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
            s_task.speech_helper.release();
            let _ = entry_task.kind;
        }
    });

    Ok(view)
}

// ---------------------------------------------------------------------------------------------
// Delivery (clipboard + optional direct paste)
// ---------------------------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn execute_delivery(
    _app: &AppHandle,
    state: &AppState,
    target: Option<&CapturedTarget>,
    text: &str,
) -> (InsertionReceipt, bool, Option<Instant>) {
    let inner = execute_delivery_macos(state, target, text);
    let pasted_dispatched = inner.pasted || inner.outcome == "unconfirmed";
    (inner, pasted_dispatched, Some(Instant::now()))
}

#[cfg(target_os = "macos")]
fn execute_delivery_macos(state: &AppState, target: Option<&CapturedTarget>, text: &str) -> InsertionReceipt {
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
                    outcome: if transcript_on_clipboard { "unconfirmed" } else { "manualOnly" }.into(),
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
                outcome: "pasted".into(),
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
            outcome: "manualOnly".into(),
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
        outcome: "manualOnly".into(),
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
            outcome: "copied".into(),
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
            outcome: "copied".into(),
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
        outcome: "manualOnly".into(),
        pasted: false,
        copied_to_clipboard: false,
        clipboard_restored: None,
        manual_paste_required: true,
        reason: Some(FallbackReason::ClipboardOwnershipLost),
        headline: "Clipboard changed — not copied".into(),
        detail,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn execute_delivery(
    app: &AppHandle,
    _state: &AppState,
    target: Option<&CapturedTarget>,
    text: &str,
) -> (InsertionReceipt, bool, Option<Instant>) {
    let session = linux::display_session();
    let copy_only = |reason: FallbackReason, detail_extra: Option<&str>| {
        copy_once_receipt(reason, detail_extra, || linux::write_clipboard_text(app, text).map(|_| ()))
    };

    if session != linux::DisplaySession::X11 {
        return copy_only(
            FallbackReason::DirectPasteUnsupported,
            Some("Wayland prevents verifying the focused field and password state across apps, so Afterquill never injects blind keystrokes."),
        );
    }
    let Some(captured) = target else {
        return copy_only(FallbackReason::NoTargetCaptured, None);
    };
    let check = linux::verify_target(captured);
    if !delivery_allows_synthetic_paste(check.change, check.secure_now, check.accessible, check.verifiable_field) {
        let (reason, extra) = if check.secure_now {
            (FallbackReason::SecureField, None)
        } else if check.change == FocusChange::TargetChanged {
            (FallbackReason::TargetChanged, None)
        } else if check.change == FocusChange::CaretMoved {
            (FallbackReason::CaretMoved, None)
        } else {
            (
                FallbackReason::FocusUnknown,
                Some("AT-SPI2 could not affirmatively verify an editable non-password field and caret, so Afterquill copied the transcript instead of sending blind keystrokes."),
            )
        };
        return copy_only(reason, extra);
    }
    let baseline = if check.readable_baseline {
        linux::observed_value_pre_paste(captured)
    } else {
        None
    };
    let expected = match (baseline.as_deref(), captured.char_range) {
        (Some(base), Some((cs, ce))) => hewn_core::insertion::atspi_char_range_to_utf16(base, cs, ce)
            .and_then(|u16_sel| expected_text_after_paste(base, u16_sel, text)),
        _ => None,
    };
    if let (Some(base), Some(exp)) = (baseline.as_deref(), expected.as_deref()) {
        if base == exp {
            return copy_only(FallbackReason::PasteNotObservable, None);
        }
    }
    // Single clipboard write attempt; never call copy_only again if it fails.
    let seq = match try_clipboard_once_before_paste(|| linux::write_clipboard_text(app, text)) {
        Ok(seq) => seq,
        Err(receipt) => return receipt,
    };
    std::thread::sleep(Duration::from_millis(30));
    let pre = linux::verify_target(captured);
    if !delivery_allows_synthetic_paste(pre.change, pre.secure_now, pre.accessible, pre.verifiable_field) {
        let still_ours = linux::still_owns_clipboard(app, seq, text);
        let reason = if pre.secure_now {
            FallbackReason::SecureField
        } else if pre.change == FocusChange::CaretMoved {
            FallbackReason::CaretMoved
        } else if pre.change == FocusChange::TargetChanged {
            FallbackReason::TargetChanged
        } else {
            FallbackReason::FocusUnknown
        };
        return if still_ours {
            (
                InsertionReceipt {
                    mode: ReceiptMode::ClipboardCopy,
                    outcome: "copied".into(),
                    pasted: false,
                    copied_to_clipboard: true,
                    clipboard_restored: None,
                    manual_paste_required: true,
                    reason: Some(reason),
                    headline: format!("Copied — press {PASTE_KEY_LABEL} to paste"),
                    detail: "Focus or field verification changed before pasting, so Afterquill left your transcript on the clipboard instead.".into(),
                },
                false,
                Some(Instant::now()),
            )
        } else {
            (
                InsertionReceipt {
                    mode: ReceiptMode::ManualOnly,
                    outcome: "manualOnly".into(),
                    pasted: false,
                    copied_to_clipboard: false,
                    clipboard_restored: None,
                    manual_paste_required: true,
                    reason: Some(FallbackReason::ClipboardOwnershipLost),
                    headline: "Clipboard changed — not copied".into(),
                    detail: "Focus and clipboard both changed before paste; newer clipboard contents were left untouched.".into(),
                },
                false,
                None,
            )
        };
    }
    if !linux::still_owns_clipboard(app, seq, text) {
        return (
            InsertionReceipt {
                mode: ReceiptMode::ManualOnly,
                outcome: "manualOnly".into(),
                pasted: false,
                copied_to_clipboard: false,
                clipboard_restored: None,
                manual_paste_required: true,
                reason: Some(FallbackReason::ClipboardOwnershipLost),
                headline: "Clipboard changed — not copied".into(),
                detail: "Another app changed the clipboard before Afterquill could paste, so Afterquill did not paste and left the newer clipboard contents untouched.".into(),
            },
            false,
            None,
        );
    }
    let dispatch_at = Instant::now();
    if !linux::send_paste_shortcut() {
        return (
            InsertionReceipt {
                mode: ReceiptMode::ClipboardCopy,
                outcome: "copied".into(),
                pasted: false,
                copied_to_clipboard: true,
                clipboard_restored: None,
                manual_paste_required: true,
                reason: Some(FallbackReason::DirectPasteUnsupported),
                headline: format!("Copied — press {PASTE_KEY_LABEL} to paste"),
                detail: format!("XTest could not inject {PASTE_KEY_LABEL}. The transcript is on your clipboard."),
            },
            false,
            Some(dispatch_at),
        );
    }
    if let (Some(base), Some(exp)) = (baseline, expected) {
        let mut landed = false;
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(35));
            match linux::observed_value_after_paste(captured) {
                Some(after) if after == exp => {
                    landed = true;
                    break;
                }
                Some(after) if after == base => {}
                _ => break,
            }
            if !linux::still_owns_clipboard(app, seq, text) {
                break;
            }
        }
        let still_ours = linux::still_owns_clipboard(app, seq, text);
        if landed {
            let flags = confirmed_paste_clipboard_flags(still_ours);
            return (
                InsertionReceipt {
                    mode: ReceiptMode::DirectPaste,
                    outcome: "pasted".into(),
                    pasted: true,
                    copied_to_clipboard: flags.copied_to_clipboard,
                    clipboard_restored: flags.clipboard_restored,
                    manual_paste_required: flags.manual_paste_required,
                    reason: None,
                    headline: "Inserted at the cursor".into(),
                    detail: "Pasted once into the AT-SPI2-verified field and confirmed the expected text. Afterquill does not automatically restore your previous clipboard.".into(),
                },
                true,
                Some(dispatch_at),
            );
        }
    }
    let still_ours = linux::still_owns_clipboard(app, seq, text);
    (
        InsertionReceipt {
            mode: ReceiptMode::ClipboardCopy,
            outcome: "unconfirmed".into(),
            pasted: false,
            copied_to_clipboard: still_ours,
            clipboard_restored: None,
            manual_paste_required: false,
            reason: None,
            headline: captured
                .info
                .app_name
                .as_deref()
                .map(|n| format!("Sent paste to {n}"))
                .unwrap_or_else(|| "Sent paste — check the field".into()),
            detail: if still_ours {
                format!("Sent {PASTE_KEY_LABEL} once to the AT-SPI2-verified X11 field, but could not confirm text readback. Paste only if text is missing.")
            } else {
                format!("Sent {PASTE_KEY_LABEL} once to the AT-SPI2-verified X11 field. Another app changed your clipboard afterwards.")
            },
        },
        true,
        Some(dispatch_at),
    )
}

#[cfg(target_os = "windows")]
fn execute_delivery(
    _app: &AppHandle,
    _state: &AppState,
    target: Option<&CapturedTarget>,
    text: &str,
) -> (InsertionReceipt, bool, Option<Instant>) {
    let copy_only = |reason: FallbackReason, detail_extra: Option<&str>| {
        copy_once_receipt(reason, detail_extra, || windows_platform::write_clipboard_text(text).map(|_| ()))
    };
    let Some(captured) = target else {
        return copy_only(FallbackReason::NoTargetCaptured, None);
    };
    let check = windows_platform::verify_target(captured);
    if !delivery_allows_synthetic_paste(check.change, check.secure_now, check.accessible, check.verifiable_field) {
        let (reason, extra) = if check.secure_now {
            (FallbackReason::SecureField, None)
        } else if check.change == FocusChange::TargetChanged {
            (FallbackReason::TargetChanged, None)
        } else if check.change == FocusChange::CaretMoved {
            (FallbackReason::CaretMoved, None)
        } else {
            (
                FallbackReason::FocusUnknown,
                Some("UI Automation and Win32 could not affirmatively verify an editable non-password control and caret, so Afterquill copied the transcript instead of sending blind keystrokes."),
            )
        };
        return copy_only(reason, extra);
    }
    let baseline = if check.readable_baseline {
        windows_platform::observed_value_pre_paste(captured)
    } else {
        None
    };
    let expected = match (baseline.as_deref(), captured.info.selected_range) {
        (Some(base), Some(sel)) => expected_text_after_paste(base, sel, text),
        _ => None,
    };
    if let (Some(base), Some(exp)) = (baseline.as_deref(), expected.as_deref()) {
        if base == exp {
            return copy_only(FallbackReason::PasteNotObservable, None);
        }
    }
    // Single clipboard write attempt; never call copy_only again if it fails.
    let seq = match try_clipboard_once_before_paste(|| windows_platform::write_clipboard_text(text)) {
        Ok(seq) => seq,
        Err(receipt) => return receipt,
    };
    std::thread::sleep(Duration::from_millis(30));
    let pre = windows_platform::verify_target(captured);
    if !delivery_allows_synthetic_paste(pre.change, pre.secure_now, pre.accessible, pre.verifiable_field) {
        let still_ours = windows_platform::still_owns_clipboard(seq, text);
        let reason = if pre.secure_now {
            FallbackReason::SecureField
        } else if pre.change == FocusChange::CaretMoved {
            FallbackReason::CaretMoved
        } else if pre.change == FocusChange::TargetChanged {
            FallbackReason::TargetChanged
        } else {
            FallbackReason::FocusUnknown
        };
        return if still_ours {
            (
                InsertionReceipt {
                    mode: ReceiptMode::ClipboardCopy,
                    outcome: "copied".into(),
                    pasted: false,
                    copied_to_clipboard: true,
                    clipboard_restored: None,
                    manual_paste_required: true,
                    reason: Some(reason),
                    headline: format!("Copied — press {PASTE_KEY_LABEL} to paste"),
                    detail: format!("{} The transcript remains on your clipboard.", reason.message()),
                },
                false,
                Some(Instant::now()),
            )
        } else {
            (
                InsertionReceipt {
                    mode: ReceiptMode::ManualOnly,
                    outcome: "manualOnly".into(),
                    pasted: false,
                    copied_to_clipboard: false,
                    clipboard_restored: None,
                    manual_paste_required: true,
                    reason: Some(FallbackReason::ClipboardOwnershipLost),
                    headline: "Clipboard changed — not copied".into(),
                    detail: "Focus and clipboard changed before paste; newer clipboard contents were left untouched.".into(),
                },
                false,
                None,
            )
        };
    }
    if !windows_platform::still_owns_clipboard(seq, text) {
        return (
            InsertionReceipt {
                mode: ReceiptMode::ManualOnly,
                outcome: "manualOnly".into(),
                pasted: false,
                copied_to_clipboard: false,
                clipboard_restored: None,
                manual_paste_required: true,
                reason: Some(FallbackReason::ClipboardOwnershipLost),
                headline: "Clipboard changed — not copied".into(),
                detail: "Another app changed the clipboard before paste; newer contents were left untouched.".into(),
            },
            false,
            None,
        );
    }
    let dispatch_at = Instant::now();
    if !windows_platform::send_paste_shortcut() {
        return (
            InsertionReceipt {
                mode: ReceiptMode::ClipboardCopy,
                outcome: "copied".into(),
                pasted: false,
                copied_to_clipboard: true,
                clipboard_restored: None,
                manual_paste_required: true,
                reason: Some(FallbackReason::DirectPasteUnsupported),
                headline: format!("Copied — press {PASTE_KEY_LABEL} to paste"),
                detail: format!("Windows did not accept synthetic {PASTE_KEY_LABEL}. The transcript is on your clipboard."),
            },
            false,
            Some(dispatch_at),
        );
    }
    if let (Some(base), Some(exp)) = (baseline, expected) {
        let mut landed = false;
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(35));
            match windows_platform::observed_value_after_paste(captured) {
                Some(after) if after == exp => {
                    landed = true;
                    break;
                }
                Some(after) if after == base => {}
                _ => break,
            }
            if !windows_platform::still_owns_clipboard(seq, text) {
                break;
            }
        }
        let still_ours = windows_platform::still_owns_clipboard(seq, text);
        if landed {
            let flags = confirmed_paste_clipboard_flags(still_ours);
            return (
                InsertionReceipt {
                    mode: ReceiptMode::DirectPaste,
                    outcome: "pasted".into(),
                    pasted: true,
                    copied_to_clipboard: flags.copied_to_clipboard,
                    clipboard_restored: flags.clipboard_restored,
                    manual_paste_required: flags.manual_paste_required,
                    reason: None,
                    headline: "Inserted at the cursor".into(),
                    detail: "Pasted once at the cursor in the original control and confirmed the expected text. Afterquill does not automatically restore your previous clipboard.".into(),
                },
                true,
                Some(dispatch_at),
            );
        }
    }
    let still_ours = windows_platform::still_owns_clipboard(seq, text);
    (
        InsertionReceipt {
            mode: ReceiptMode::ClipboardCopy,
            outcome: "unconfirmed".into(),
            pasted: false,
            copied_to_clipboard: still_ours,
            clipboard_restored: None,
            manual_paste_required: false,
            reason: None,
            headline: captured
                .info
                .app_name
                .as_deref()
                .map(|n| format!("Sent paste to {n}"))
                .unwrap_or_else(|| "Sent paste — check the field".into()),
            detail: if still_ours {
                "Sent Ctrl+V once to the verified window. Check the field and paste only if text is missing.".into()
            } else {
                "Sent Ctrl+V once to the verified window. Another app changed your clipboard afterwards.".into()
            },
        },
        true,
        Some(dispatch_at),
    )
}

// ---------------------------------------------------------------------------------------------
// Overlay + window control
// ---------------------------------------------------------------------------------------------

fn show_overlay(app: &AppHandle) {
    let Some(window) = app.get_webview_window("overlay") else {
        return;
    };
    if let Some(monitor) = window.current_monitor().ok().flatten().or_else(|| window.primary_monitor().ok().flatten()) {
        let scale = monitor.scale_factor();
        let size = monitor.size();
        let pos = monitor.position();
        let w = 64.0f64;
        let h = 26.0f64;
        let x = pos.x as f64 + ((size.width as f64) - w * scale).max(0.0) / 2.0;
        let y = pos.y as f64 + (size.height as f64) - (h + 34.0) * scale;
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
        let _ = window.set_ignore_cursor_events(true);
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

fn schedule_overlay_hide(_app: AppHandle, _session_id: String, _generation: u64, _delay_ms: u64) {
    // The quiet 64x26 indicator never displays completion, copy, or error states.
    // Visibility is strictly bound to active shortcut/hands-free capture via refresh_indicator_and_tray.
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
        task: None,
        source_text: None,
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
        target: None,
        mode: TriggerMode::Toggle,
        task: SpeechTask::Transcribe,
        output_mode: OutputMode::Plain,
        cancel: Arc::new(AtomicBool::new(false)),
        rewrite_cancel: None,
        delivery_claimed: false,
        release_at: None,
    };
    state.lock().session = Some(active);
    schedule_escape_reconcile(app, state);
    refresh_indicator_and_tray(app, state);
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
    _hide_overlay_after_ms: Option<u64>,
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
    {
        let mut g = state.gesture.lock().unwrap_or_else(|p| p.into_inner());
        let _ = g.handle(DictationGestureEvent::Reset);
    }
    schedule_escape_reconcile(app, state);
    refresh_indicator_and_tray(app, state);
    emit_session(app, &view);
}

fn record_history_once(
    app: &AppHandle,
    state: &Arc<AppState>,
    session_id: &str,
    text: &str,
    app_name: Option<&str>,
) {
    let (settings, should_record) = {
        let inner = state.lock();
        let valid = inner.settings.save_history
            && inner
                .session
                .as_ref()
                .is_some_and(|s| {
                    s.view.id == session_id
                        && s.view.stage != SessionStage::Cancelled
                        && s.view.source != SessionSource::Typed
                });
        (inner.settings.clone(), valid)
    };
    if !should_record {
        return;
    }
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    {
        let mut rec = state.recorded_history_session.lock().unwrap_or_else(|p| p.into_inner());
        if rec.as_deref() == Some(session_id) {
            return;
        }
        *rec = Some(session_id.to_string());
    }
    let epoch = state.history_epoch.load(Ordering::SeqCst);
    let app_clone = app.clone();
    let state_clone = state.clone();
    let app_name_owned = app_name.map(|s| s.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(_guard) = lock_history(&state_clone) else {
            return;
        };
        if state_clone.history_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        if !state_clone.lock().settings.save_history {
            return;
        }
        if let Ok(entries) = append_history_entry(
            &state_clone.paths,
            &settings,
            &trimmed,
            app_name_owned,
            now_unix(),
        ) {
            state_clone.lock().history = entries.clone();
            bump_history_revision(&state_clone);
            emit_history(&app_clone, &state_clone, entries);
        }
    });
}

fn speech_task_for_prefs(prefs: &ResolvedPreferences) -> (OutputMode, SpeechTask) {
    let mode = effective_output_mode(prefs.output_mode, prefs.hi_script);
    let task = if mode == OutputMode::TranslateToEnglish {
        SpeechTask::TranslateToEnglish
    } else {
        SpeechTask::Transcribe
    };
    (mode, task)
}

fn capture_platform_target() -> Option<CapturedTarget> {
    #[cfg(target_os = "macos")]
    {
        macos::capture_target()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::capture_target()
    }
    #[cfg(target_os = "windows")]
    {
        windows_platform::capture_target()
    }
}

fn prepare_speech_helper_if_enabled(state: &Arc<AppState>, model: &InstalledModel) {
    if !state.lock().settings.warm_speech_helper {
        return;
    }
    let Some(helper_bin) = discover_desktop_worker(HELPER_BIN) else {
        return;
    };
    let Ok(model_path) = model.primary_path(&state.paths) else {
        return;
    };
    let model_id = model.id.clone();
    let s = state.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = s.speech_helper.prepare(
            &helper_bin,
            &model_id,
            &model_path,
            HELPER_PREPARE_TIMEOUT,
            &s.helper_prepare_cancel,
        );
    });
}

fn begin_dictation(app: &AppHandle, state: &Arc<AppState>, mode: TriggerMode) -> SessionView {
    if !can_begin_capture(state.recording.is_recording(), state.is_pipeline_busy()) {
        return current_view(state).unwrap_or_else(|| {
            empty_view(
                format!("busy-{}", state.generation.load(Ordering::SeqCst)),
                state.generation.load(Ordering::SeqCst),
                SessionSource::Microphone,
            )
        });
    }
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let id = format!("mic-{generation}-{}", now_unix());
    cancel_previous_session(state);
    if state.recording.is_recording() {
        state.recording.cancel();
    }
    *state.recorded_history_session.lock().unwrap_or_else(|p| p.into_inner()) = None;

    let source = SessionSource::Microphone;
    let whisper = discover_desktop_worker(WHISPER_BIN);
    let perms = permission_status();

    // Resolve preferences once at shortcut press using the destination app, never our own window.
    let captured = capture_platform_target();
    let (app_id, app_name, resolved) = {
        let inner = state.lock();
        let (app_id, app_name) = match &captured {
            Some(t) => (Some(t.info.app_id.clone()), t.info.app_name.clone()),
            None => (None, None),
        };
        let resolved = resolve_preferences(&inner.prefs, &inner.overrides, app_id.as_deref());
        (app_id, app_name, resolved)
    };
    let (output_mode, task) = speech_task_for_prefs(&resolved);
    let speech = speech_ready(state, resolved.spoken_language, task);

    let Some(speech_model) = speech else {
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
        return view;
    };
    if task == SpeechTask::TranslateToEnglish && !supports_english_translation(&speech_model) {
        return install_error_session(
            app,
            state,
            id,
            generation,
            source,
            SessionErrorInfo {
                code: "translationModelRequired".into(),
                message: format!(
                    "Translate to English requires the curated {ENGLISH_TRANSLATION_MODEL_ID} speech model. Install it in Local models or switch back to Plain transcription."
                ),
                next_action: NextAction::OpenModels,
                retryable: true,
            },
            Some(resolved),
        );
    }
    if whisper.is_none() {
        return install_error_session(
            app,
            state,
            id,
            generation,
            source,
            SessionErrorInfo {
                code: "missingSpeechWorker".into(),
                message: "The local whisper.cpp worker (whisper-cli) is not available inside this app bundle, so dictation cannot run. Reinstall Afterquill; nothing was recorded.".into(),
                next_action: NextAction::OpenModels,
                retryable: true,
            },
            Some(resolved),
        );
    }
    if !perms.microphone_authorized {
        let (message, next) = match perms.microphone.as_str() {
            "notDetermined" => (
                "Microphone access has not been granted yet. Open Afterquill Setup and allow microphone access, then try again. Nothing was recorded.".to_string(),
                NextAction::OpenSetup,
            ),
            "denied" | "restricted" => (
                "Microphone access is denied in system settings. Enable Afterquill for microphone access, then try again. Nothing was recorded.".to_string(),
                NextAction::OpenMicSettings,
            ),
            _ => (
                "No microphone input device is available. Connect a microphone and check your system sound settings.".to_string(),
                NextAction::OpenSetup,
            ),
        };
        return install_error_session(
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
    }

    if let Err(msg) = state.recording.start() {
        return install_error_session(
            app,
            state,
            id,
            generation,
            source,
            SessionErrorInfo {
                code: "microphoneUnavailable".into(),
                message: format!("{msg} Check your system microphone settings and input device, then try again."),
                next_action: NextAction::OpenSetup,
                retryable: true,
            },
            Some(resolved),
        );
    }

    let mut view = empty_view(id.clone(), generation, source);
    view.stage = SessionStage::Recording;
    view.app_id = app_id;
    view.app_name = app_name;
    view.target_captured = captured.is_some();
    view.preferences = Some(resolved);
    view.trigger_mode = Some(mode);
    view.task = Some(task);
    let active = ActiveSession {
        view: view.clone(),
        target: captured,
        mode,
        task,
        output_mode,
        cancel: Arc::new(AtomicBool::new(false)),
        rewrite_cancel: None,
        delivery_claimed: false,
        release_at: None,
    };
    state.lock().session = Some(active);
    schedule_escape_reconcile(app, state);
    refresh_indicator_and_tray(app, state);
    emit_session(app, &view);
    prepare_speech_helper_if_enabled(state, &speech_model);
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
    stop_recording_and_transcribe_at(app, state, Instant::now());
}

fn stop_recording_and_transcribe_at(app: AppHandle, state: Arc<AppState>, release_at: Instant) {
    // Hide the 64x26 indicator synchronously before WAV finalization or worker launch.
    refresh_indicator_and_tray(&app, &state);
    let session_info = {
        let mut inner = state.lock();
        inner.session.as_mut().map(|s| {
            s.release_at = Some(release_at);
            (
                s.view.id.clone(),
                s.view.generation,
                s.cancel.clone(),
                s.view.stage,
                s.mode,
                s.task,
                s.output_mode,
            )
        })
    };
    let Some((id, generation, cancel, stage, mode, task, _output_mode)) = session_info else {
        schedule_escape_reconcile(&app, &state);
        state.recording.cancel();
        refresh_indicator_and_tray(&app, &state);
        return;
    };
    if stage != SessionStage::Recording {
        state.recording.cancel();
        refresh_indicator_and_tray(&app, &state);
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
                None,
            );
            return;
        }
    };
    refresh_indicator_and_tray(&app, &state);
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
            None,
        );
        return;
    }

    let (language, warm_helper_enabled, latency_enabled) = {
        let mut inner = state.lock();
        let warm = inner.settings.warm_speech_helper;
        let latency = inner.settings.latency_diagnostics;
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
        (language, warm, latency)
    };
    state.pipeline_busy.store(true, Ordering::SeqCst);
    schedule_escape_reconcile(&app, &state);

    let Some(model) = speech_ready(&state, language, task) else {
        state.pipeline_busy.store(false, Ordering::SeqCst);
        fail_active_session(&app, &state, &id, generation, "missingSpeechModel", "The speech model is no longer available. Open Local models to reinstall it; the audio was not sent anywhere.".into(), NextAction::OpenModels, true, None);
        return;
    };
    let Some(whisper) = discover_desktop_worker(WHISPER_BIN) else {
        state.pipeline_busy.store(false, Ordering::SeqCst);
        fail_active_session(&app, &state, &id, generation, "missingSpeechWorker", "The local whisper-cli worker is not available. Reinstall Afterquill; the audio was not sent anywhere.".into(), NextAction::OpenModels, true, None);
        return;
    };
    let helper_bin = if warm_helper_enabled {
        discover_desktop_worker(HELPER_BIN)
    } else {
        None
    };
    let trigger_label = match mode {
        TriggerMode::Hold => "hold",
        TriggerMode::HandsFree => "hands-free",
        TriggerMode::Toggle => "toggle",
    };

    let app_task = app.clone();
    let state_task = state.clone();
    let id_task = id.clone();
    tauri::async_runtime::spawn(async move {
        let s_inner = state_task.clone();
        let tmp_dir = state_task.paths.tmp_dir();
        let wav_path = hewn_runtime::temp::unique_temp_path(&tmp_dir, "capture", Some("wav"));
        let cancel_worker = cancel.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = write_wav_16k(&wav_path, &buffer.samples, buffer.sample_rate) {
                let error = if buffer.samples.is_empty() { WorkerError::NoSpeech } else { WorkerError::TempFile(e) };
                return (Err(error), None, None, None);
            }
            let _wav_guard = TempGuard::new(&wav_path);
            let wav_done_ms = release_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
            let worker_start = Instant::now();
            let workers = DictationWorkers {
                paths: &s_inner.paths,
                whisper_cli: whisper,
                helper: helper_bin.map(|bin| (bin, &s_inner.speech_helper)),
                llama_cli: discover_desktop_llama(),
                timeout: Duration::from_secs(60),
                cancel: &cancel_worker,
            };
            let outcome = transcribe_dictation(&workers, model, &wav_path, language, task);
            let worker_call_ms = worker_start.elapsed().as_millis().min(u64::MAX as u128) as u64;
            (outcome, Some(wav_done_ms), Some(worker_call_ms), Some(release_at))
        })
        .await;
        match result {
            Ok((Ok(output), wav_done_ms, worker_call_ms, rel)) => {
                handle_asr_success(
                    app_task,
                    state_task,
                    id_task,
                    generation,
                    output,
                    trigger_label,
                    latency_enabled,
                    wav_done_ms,
                    worker_call_ms,
                    rel,
                );
            }
            Ok((Err(err), wav_done_ms, worker_call_ms, _rel)) => {
                state_task.pipeline_busy.store(false, Ordering::SeqCst);
                if latency_enabled {
                    let rec = LatencyRecord::from_timings(
                        trigger_label,
                        "error",
                        false,
                        wav_done_ms,
                        None,
                        None,
                        None,
                        worker_call_ms,
                        None,
                        None,
                    );
                    let _ = append_latency_record(&state_task.paths, &rec);
                }
                let (code, msg) = match &err {
                    WorkerError::Cancelled => return,
                    WorkerError::TimedOut => ("asrTimeout", "Local transcription timed out and was stopped. Try a shorter phrase.".to_string()),
                    WorkerError::NoSpeech => ("noSpeech", format!("{err}. Hold {MAIN_SHORTCUT_DISPLAY} while you speak and release when done.")),
                    other => ("asrFailed", format!("Local transcription failed: {other}. Nothing was sent anywhere; try again.")),
                };
                fail_active_session(&app_task, &state_task, &id_task, generation, code, msg, NextAction::RetryDictation, true, None);
            }
            Err(join_err) => {
                state_task.pipeline_busy.store(false, Ordering::SeqCst);
                fail_active_session(&app_task, &state_task, &id_task, generation, "asrFailed", format!("The local transcription task stopped unexpectedly ({join_err}). Try again."), NextAction::RetryDictation, true, None);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_asr_success(
    app: AppHandle,
    state: Arc<AppState>,
    id: String,
    generation: u64,
    output: DictationOutput,
    trigger_label: &str,
    latency_enabled: bool,
    wav_done_ms: Option<u64>,
    worker_call_ms: Option<u64>,
    release_at: Option<Instant>,
) {
    let parsed = {
        let mut inner = state.lock();
        let glossary_terms = inner.glossary.terms();
        let Some(session) = inner
            .session
            .as_mut()
            .filter(|s| s.view.id == id && s.view.generation == generation)
        else {
            state.pipeline_busy.store(false, Ordering::SeqCst);
            return;
        };
        if session.view.stage != SessionStage::Transcribing || session.cancel.load(Ordering::SeqCst) {
            state.pipeline_busy.store(false, Ordering::SeqCst);
            return;
        }
        let Some(mut prefs) = session.view.preferences.clone() else {
            state.pipeline_busy.store(false, Ordering::SeqCst);
            return;
        };
        // A failed translation is a plain transcript, and must be handled as one.
        let task = output.task;
        if output.translation_error.is_some() {
            session.output_mode = OutputMode::Plain;
            prefs.output_mode = Some(OutputMode::Plain);
            session.view.preferences = Some(prefs.clone());
            session.task = task;
            session.view.task = Some(task);
        }
        let output_mode = session.output_mode;
        let original = output.text.clone();
        let started = Instant::now();
        let auto = prefs.spoken_language == SpokenLanguage::Auto;
        let detected = output
            .detected_language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let detection_unknown = auto && detected.is_none() && task != SpeechTask::TranslateToEnglish;
        let mut render = if task == SpeechTask::TranslateToEnglish {
            // One-pass Whisper English translation returns one English stream; no bogus script
            // mismatch warning is invented from the source-language hint.
            RenderResult {
                original: original.clone(),
                rendered: original.clone(),
                status: RenderStatus::Rendered,
                mappings: baseline_mappings(&original, &[]),
                warnings: Vec::new(),
                errors: Vec::new(),
                preferences: prefs.clone(),
                pack_versions: PackVersions::builtin(),
                lexicon_versions: LexiconVersions::builtin(),
                automatic_insert_allowed: true,
                fallback_available: true,
            }
        } else {
            render_transcript(&RenderInput {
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
            })
        };
        render.add_review_warnings(speech_quality_warnings(
            &original,
            prefs.spoken_language,
            detected.as_deref(),
            output.speech_path(),
        ));
        if let Some(reason) = &output.translation_error {
            render.add_review_warnings(vec![RenderWarning {
                code: RenderWarningCode::TranslationFailed,
                message: format!("Afterquill could not translate this, so here is what you said. Reason: {reason}."),
                source_range: None,
            }]);
        }
        if let Some(reason) = &output.needs_review {
            render.add_review_warnings(vec![RenderWarning {
                code: RenderWarningCode::IncompleteTranscript,
                message: reason.clone(),
                source_range: None,
            }]);
        }
        let render_ms = started.elapsed().as_millis() as u64;
        session.view.original_asr = Some(original);
        session.view.source_text = output.source_text.clone();
        session.view.timings.asr_ms = Some(output.elapsed_ms);
        session.view.render = Some(render.clone());
        session.view.timings.render_ms = Some(render_ms);
        session.view.detected_language = detected;
        session.view.detection_unknown = detection_unknown;
        session.view.stage = SessionStage::Review;
        (prefs, render, output_mode, render_ms)
    };
    let (_prefs, render, output_mode, render_ms) = parsed;
    schedule_escape_reconcile(&app, &state);

    let rewrite_enabled = state.lock().settings.rewrite_enabled;
    let wants_rewrite = rewrite_enabled
        && rewrite_ready(&state).is_some()
        && discover_desktop_llama().is_some();
    // Matches PR #8 DeliveryPolicy.swift: garbled speech and Beta languages never auto-paste.
    // The user must always see that their words were not translated, or that some are missing.
    let dictation_problem = render.warnings.iter().any(|w| w.code.is_about_dictation());
    let rendered = render.status != RenderStatus::Failed && render.errors.is_empty();
    let route = if dictation_problem || (rendered && warnings_require_review(&render.warnings)) {
        DeliveryRoute::OpenReview { run_rewrite: false }
    } else {
        decide_delivery_route(
            wants_rewrite,
            render.status,
            !render.errors.is_empty(),
            !render.warnings.is_empty(),
            &render.original,
            &render.rendered,
            render.errors.first().map(|e| e.message.as_str()),
            output_mode,
        )
    };

    match route {
        DeliveryRoute::OpenReview { run_rewrite } => {
            state.pipeline_busy.store(false, Ordering::SeqCst);
            if latency_enabled {
                let confirm_ms = release_at.map(|r| r.elapsed().as_millis().min(u64::MAX as u128) as u64);
                let rec = LatencyRecord::from_timings(
                    trigger_label,
                    "review",
                    false,
                    wav_done_ms,
                    None,
                    confirm_ms,
                    None,
                    worker_call_ms,
                    Some(render_ms),
                    Some(&output.timings),
                );
                let _ = append_latency_record(&state.paths, &rec);
            }
            {
                let mut inner = state.lock();
                if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
                    session.view.stage = SessionStage::Review;
                    if run_rewrite {
                        session.view.rewrite_state = RewriteState::Running;
                    }
                }
            }
            if let Some(v) = current_view(&state) {
                emit_session(&app, &v);
            }
            show_main_window(&app);
            if run_rewrite {
                start_rewrite_task(app, state, id, generation);
            }
        }
        DeliveryRoute::CopyOnlyNoFocusSteal { text, reason } => {
            {
                let mut inner = state.lock();
                if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
                    session.view.error = Some(SessionErrorInfo {
                        code: "renderFailed".into(),
                        message: format!("{reason} Original transcript kept; review in Afterquill if needed."),
                        next_action: NextAction::None,
                        retryable: false,
                    });
                }
            }
            if let Some(v) = current_view(&state) {
                emit_session(&app, &v);
            }
            deliver_auto(
                app,
                state,
                id,
                generation,
                Some(text),
                false,
                trigger_label,
                latency_enabled,
                wav_done_ms,
                worker_call_ms,
                Some(render_ms),
                Some(output.timings),
                release_at,
            );
        }
        DeliveryRoute::DirectDeliver { text, has_warning } => {
            if has_warning {
                let msg = render
                    .warnings
                    .first()
                    .map(|w| w.message.clone())
                    .unwrap_or_else(|| "Review note available in Afterquill.".into());
                let mut inner = state.lock();
                if let Some(session) = inner.session.as_mut().filter(|s| s.view.id == id && s.view.generation == generation) {
                    session.view.error = Some(SessionErrorInfo {
                        code: "renderWarning".into(),
                        message: msg,
                        next_action: NextAction::None,
                        retryable: false,
                    });
                }
            }
            if let Some(v) = current_view(&state) {
                emit_session(&app, &v);
            }
            deliver_auto(
                app,
                state,
                id,
                generation,
                Some(text),
                true,
                trigger_label,
                latency_enabled,
                wav_done_ms,
                worker_call_ms,
                Some(render_ms),
                Some(output.timings),
                release_at,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn deliver_auto(
    app: AppHandle,
    state: Arc<AppState>,
    id: String,
    generation: u64,
    override_text: Option<String>,
    allow_auto_paste: bool,
    trigger_label: &str,
    latency_enabled: bool,
    wav_done_ms: Option<u64>,
    worker_call_ms: Option<u64>,
    render_ms: Option<u64>,
    timings: Option<hewn_runtime::workers::TranscriptionTimings>,
    release_at: Option<Instant>,
) {
    let (text, target, app_name) = {
        let mut inner = state.lock();
        let Some(session) = inner
            .session
            .as_mut()
            .filter(|s| s.view.id == id && s.view.generation == generation)
        else {
            state.pipeline_busy.store(false, Ordering::SeqCst);
            return;
        };
        let cancelled = session.cancel.load(Ordering::SeqCst) || session.view.stage == SessionStage::Cancelled;
        let Some(text) = override_text.or_else(|| session.view.render.as_ref().map(|r| r.rendered.clone())) else {
            state.pipeline_busy.store(false, Ordering::SeqCst);
            return;
        };
        if try_claim_delivery(session.view.committed, session.delivery_claimed, cancelled).is_err() {
            state.pipeline_busy.store(false, Ordering::SeqCst);
            return;
        }
        session.delivery_claimed = true;
        session.view.stage = SessionStage::Inserting;
        let view = session.view.clone();
        let app_name = session.view.app_name.clone();
        let target = if allow_auto_paste {
            session.target.clone()
        } else {
            None
        };
        drop(inner);
        emit_session(&app, &view);
        (text, target, app_name)
    };

    let (receipt, paste_dispatched, dispatch_at) = execute_delivery(&app, &state, target.as_ref(), &text);
    let confirmation_at = Instant::now();
    state.pipeline_busy.store(false, Ordering::SeqCst);

    if latency_enabled {
        let rel_dispatch = release_at.zip(dispatch_at).map(|(r, d)| d.saturating_duration_since(r).as_millis().min(u64::MAX as u128) as u64);
        let rel_confirm = release_at.map(|r| confirmation_at.saturating_duration_since(r).as_millis().min(u64::MAX as u128) as u64);
        let disp_confirm = dispatch_at.map(|d| confirmation_at.saturating_duration_since(d).as_millis().min(u64::MAX as u128) as u64);
        let rec = LatencyRecord::from_timings(
            trigger_label,
            &receipt.outcome,
            paste_dispatched,
            wav_done_ms,
            rel_dispatch,
            rel_confirm,
            disp_confirm,
            worker_call_ms,
            render_ms,
            timings.as_ref(),
        );
        let _ = append_latency_record(&state.paths, &rec);
    }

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
                let delivered = receipt.pasted || receipt.copied_to_clipboard || receipt.outcome == "unconfirmed";
                session.view.insertion = Some(receipt.clone());
                session.view.committed = delivered;
                if receipt.mode == ReceiptMode::ManualOnly {
                    session.view.stage = SessionStage::Error;
                    session.view.error = Some(SessionErrorInfo {
                        code: "deliveryNotCompleted".into(),
                        message: format!("{} {}", receipt.headline, receipt.detail),
                        next_action: NextAction::RetryDictation,
                        retryable: true,
                    });
                } else {
                    session.view.stage = SessionStage::Ready;
                }
                finalized = Some(session.view.clone());
            }
        }
    }
    if let Some(view) = finalized {
        if view.committed {
            record_history_once(&app, &state, &id, &text, app_name.as_deref());
        }
        emit_session(&app, &view);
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
    let was_recording = s.recording.is_recording();
    let was_hands_free = {
        let mut g = s.gesture.lock().unwrap_or_else(|p| p.into_inner());
        let hf = g.is_hands_free();
        let _ = g.handle(DictationGestureEvent::Reset);
        hf
    };
    if was_recording {
        let mode = s.lock().session.as_ref().map(|sess| sess.mode);
        if was_hands_free || mode == Some(TriggerMode::Toggle) {
            stop_recording_and_transcribe(app, s.clone());
        } else {
            on_escape(&app);
        }
        return current_view(&s).unwrap_or_else(|| empty_view(format!("ui-{}", s.generation.load(Ordering::SeqCst)), s.generation.load(Ordering::SeqCst), SessionSource::Microphone));
    }
    begin_dictation(&app, &s, TriggerMode::Toggle)
}

#[tauri::command]
fn stop_dictation(app: AppHandle, state: State<'_, Arc<AppState>>) {
    let s = state.inner().clone();
    {
        let mut g = s.gesture.lock().unwrap_or_else(|p| p.into_inner());
        let _ = g.handle(DictationGestureEvent::Reset);
    }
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
    let sample = state.recording.indicator_sample();
    AudioLevel {
        level: sample.current as f32,
        delayed_level: sample.delayed as f32,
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
        let mut prefs = resolve_preferences(&inner.prefs, &inner.overrides, None);
        match effective_output_mode(prefs.output_mode, prefs.hi_script) {
            OutputMode::TranslateToEnglish | OutputMode::Plain => {
                prefs.output_mode = Some(OutputMode::Plain);
                prefs.hi_script = ScriptPreference::Native;
                prefs.kn_script = ScriptPreference::Native;
            }
            OutputMode::Hinglish => {
                prefs.output_mode = Some(OutputMode::Hinglish);
                prefs.hi_script = ScriptPreference::Romanized;
                prefs.kn_script = ScriptPreference::Native;
            }
        }
        drop(inner);
        let render = render_for_prefs(&state, &text, &prefs);
        (prefs, render)
    };
    let mut view = empty_view(id, generation, SessionSource::Typed);
    view.stage = SessionStage::Review;
    view.preferences = Some(prefs);
    view.original_asr = Some(text);
    view.render = Some(render);
    view.task = Some(SpeechTask::Transcribe);
    let active = ActiveSession {
        view: view.clone(),
        target: None,
        mode: TriggerMode::Toggle,
        task: SpeechTask::Transcribe,
        output_mode: OutputMode::Plain,
        cancel: Arc::new(AtomicBool::new(false)),
        rewrite_cancel: None,
        delivery_claimed: false,
        release_at: None,
    };
    state.lock().session = Some(active);
    {
        let mut g = state.gesture.lock().unwrap_or_else(|p| p.into_inner());
        let _ = g.handle(DictationGestureEvent::Reset);
    }
    schedule_escape_reconcile(&app, &state);
    refresh_indicator_and_tray(&app, &state);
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
    if session.task == SpeechTask::TranslateToEnglish {
        return Err("English translation sessions have no source transcript to re-render.".into());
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
    let mut render = render_transcript(&RenderInput {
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
    if let Some(previous) = session.view.render.take() {
        render.add_review_warnings(previous.warnings.into_iter().filter(|w| w.code.is_about_dictation()).collect());
    }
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
    {
        let mut g = s.gesture.lock().unwrap_or_else(|p| p.into_inner());
        let _ = g.handle(DictationGestureEvent::Reset);
    }
    schedule_escape_reconcile(&app, &s);
    s.recording.cancel();
    emit_session(&app, &view);
    refresh_indicator_and_tray(&app, &s);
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
        let target = session.target.clone();
        (text, app_name, target)
    };
    let (receipt, _, _) = execute_delivery(&app, &s, target.as_ref(), &text);
    let delivered = receipt.pasted || receipt.copied_to_clipboard || receipt.outcome == "unconfirmed";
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
        record_history_once(&app, &s, &session_id, &text, app_name.as_deref());
    }
    emit_session(&app, &view);
    Ok(receipt)
}

fn write_platform_clipboard_once(app: &AppHandle, text: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        macos::write_clipboard_text(text).map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::write_clipboard_text(app, text).map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = app;
        windows_platform::write_clipboard_text(text).map(|_| ())
    }
}

/// Copy the chosen draft text without closing or committing the review session.
/// Explicit user Copy counts as once-only History approval for completed microphone sessions.
#[tauri::command]
fn copy_session(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    session_id: String,
    choice: String,
    accepted_hunk_ids: Option<Vec<usize>>,
) -> Result<InsertionReceipt, String> {
    let s = state.inner().clone();
    let (text, app_name) = resolve_review_text(&s, &session_id, &choice, accepted_hunk_ids.as_deref().unwrap_or(&[]))?;
    match write_platform_clipboard_once(&app, &text) {
        Ok(()) => {
            record_history_once(&app, &s, &session_id, &text, app_name.as_deref());
            Ok(InsertionReceipt {
                mode: ReceiptMode::ClipboardCopy,
                outcome: "copied".into(),
                pasted: false,
                copied_to_clipboard: true,
                clipboard_restored: None,
                manual_paste_required: true,
                reason: None,
                headline: "Copied".into(),
                detail: format!("The selected version is on your clipboard. Press {PASTE_KEY_LABEL} in the destination field to paste it."),
            })
        }
        Err(e) => Err(format!("Clipboard write failed: {e}")),
    }
}

/// Explicit clipboard copy for History entries or user-requested Copy actions.
#[tauri::command]
fn copy_text(app: AppHandle, text: String) -> Result<(), String> {
    write_platform_clipboard_once(&app, &text)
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
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::open_data_folder(&state.paths.root)
    }
    #[cfg(target_os = "windows")]
    {
        windows_platform::open_data_folder(&state.paths.root)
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
            appearance: EVENT_APPEARANCE.into(),
            history: EVENT_HISTORY.into(),
        },
    }
}

// ---------------------------------------------------------------------------------------------
// Shortcut gesture handlers and app setup
// ---------------------------------------------------------------------------------------------

fn discard_tentative_capture(app: &AppHandle, state: &Arc<AppState>) {
    state.recording.cancel();
    let mut should_clear = false;
    {
        let mut inner = state.lock();
        if let Some(session) = inner.session.as_ref() {
            if session.view.stage == SessionStage::Recording {
                session.cancel.store(true, Ordering::SeqCst);
                should_clear = true;
            }
        }
        if should_clear {
            inner.session = None;
        }
    }
    if !should_clear {
        // Capture never started (e.g. missing model/mic): reset pending double-tap safely.
        let mut g = state.gesture.lock().unwrap_or_else(|p| p.into_inner());
        let _ = g.handle(DictationGestureEvent::Reset);
    }
    schedule_escape_reconcile(app, state);
    refresh_indicator_and_tray(app, state);
}

fn handle_gesture_event(app: &AppHandle, state: &Arc<AppState>, event: DictationGestureEvent) {
    let effect = {
        let mut g = state.gesture.lock().unwrap_or_else(|p| p.into_inner());
        if !shortcut_gesture_events_allowed(&g, state.recording.is_recording(), state.is_pipeline_busy()) {
            return;
        }
        g.handle(event)
    };
    if effect == DictationGestureEffect::None {
        return;
    }
    refresh_indicator_and_tray(app, state);
    match effect {
        DictationGestureEffect::StartShortcutCapture => {
            let _ = begin_dictation(app, state, TriggerMode::Hold);
        }
        DictationGestureEffect::DiscardFirstTap => {
            discard_tentative_capture(app, state);
        }
        DictationGestureEffect::FinishCapture => {
            stop_recording_and_transcribe_at(app.clone(), state.clone(), Instant::now());
        }
        DictationGestureEffect::LatchHandsFree => {
            let updated = {
                let mut inner = state.lock();
                if let Some(session) = inner.session.as_mut() {
                    if session.view.stage == SessionStage::Recording {
                        session.mode = TriggerMode::HandsFree;
                        session.view.trigger_mode = Some(TriggerMode::HandsFree);
                        Some(session.view.clone())
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(view) = updated {
                emit_session(app, &view);
            }
        }
        DictationGestureEffect::CancelCapture => {
            cancel_active_dictation(app, state);
        }
        DictationGestureEffect::ClearPending | DictationGestureEffect::None => {}
    }
    refresh_indicator_and_tray(app, state);
}

fn cancel_active_dictation(app: &AppHandle, state: &Arc<AppState>) {
    let active = {
        let inner = state.lock();
        inner.session.as_ref().map(|s| (s.view.id.clone(), s.view.stage))
    };
    state.recording.cancel();
    if let Some((id, stage)) = active {
        if matches!(stage, SessionStage::Recording | SessionStage::Transcribing | SessionStage::Rendering | SessionStage::Inserting) {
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
            schedule_escape_reconcile(app, state);
            if let Some(view) = updated {
                emit_session(app, &view);
            }
            refresh_indicator_and_tray(app, state);
            return;
        }
    }
    schedule_escape_reconcile(app, state);
    refresh_indicator_and_tray(app, state);
}

fn on_shortcut_pressed(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    // Deduplicate OS key-repeat events while physically held.
    if state.hotkey_down.swap(true, Ordering::SeqCst) {
        return;
    }
    let at_ms = state.now_ms();
    handle_gesture_event(app, &state, DictationGestureEvent::ShortcutDown { at_ms });
}

fn on_shortcut_released(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    if !state.hotkey_down.swap(false, Ordering::SeqCst) {
        return;
    }
    let at_ms = state.now_ms();
    handle_gesture_event(app, &state, DictationGestureEvent::ShortcutUp { at_ms });
}

fn on_escape(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let at_ms = state.now_ms();
    let gesture_effect = {
        let mut g = state.gesture.lock().unwrap_or_else(|p| p.into_inner());
        g.handle(DictationGestureEvent::Escape { at_ms })
    };
    if gesture_effect == DictationGestureEffect::CancelCapture
        || escape_should_cancel_capture(state.recording.is_recording(), state.is_pipeline_busy())
    {
        cancel_active_dictation(app, &state);
    } else {
        schedule_escape_reconcile(app, &state);
        refresh_indicator_and_tray(app, &state);
    }
}

fn build_state(paths: HewnPaths) -> Result<Arc<AppState>, String> {
    paths.ensure().map_err(|e| format!("cannot create local data folder: {e}"))?;
    let _ = cleanup_stale_files(&paths.tmp_dir());
    let prefs = load_preferences(&paths).unwrap_or_default();
    let overrides = load_overrides(&paths).unwrap_or_default();
    let mut settings = load_app_settings(&paths).unwrap_or_default();
    settings.shortcut = MAIN_SHORTCUT_ACCELERATOR.into();
    let glossary = load_glossary(&paths).unwrap_or_default();
    let history = if settings.save_history {
        load_history_with_settings_report(&paths, &settings, now_unix())
            .map(|(entries, _)| entries)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let tmp_dir = paths.tmp_dir();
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
        speech_helper: WarmSpeechManager::with_temp_dir(HELPER_IDLE_TIMEOUT, tmp_dir),
        helper_prepare_cancel: AtomicBool::new(false),
        gesture: Mutex::new(DictationGesture::default()),
        history_lock: Mutex::new(()),
        history_epoch: AtomicU64::new(0),
        history_revision: AtomicU64::new(0),
        recorded_history_session: Mutex::new(None),
        pipeline_busy: AtomicBool::new(false),
        shortcut_epoch: Instant::now(),
        indicator_visible: AtomicBool::new(false),
        tray_dictate_item: Mutex::new(None),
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
            let state = app.state::<Arc<AppState>>().inner().clone();
            let at_ms = state.now_ms();
            match action {
                macos::OptionAction::Press => {
                    handle_gesture_event(&app, &state, DictationGestureEvent::ShortcutDown { at_ms });
                }
                macos::OptionAction::Release => {
                    handle_gesture_event(&app, &state, DictationGestureEvent::ShortcutUp { at_ms });
                }
                macos::OptionAction::ComboCancel => {
                    handle_gesture_event(&app, &state, DictationGestureEvent::ShortcutCombination { at_ms });
                }
                macos::OptionAction::OtherInput => {
                    handle_gesture_event(&app, &state, DictationGestureEvent::OtherInput { at_ms });
                }
                macos::OptionAction::Escape => {
                    on_escape(&app);
                }
                macos::OptionAction::Interrupt => {
                    handle_gesture_event(&app, &state, DictationGestureEvent::Interrupt { at_ms });
                }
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
            get_history_state,
            list_history,
            delete_history_entry_cmd,
            clear_history,
            clear_latency_log_cmd,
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
            copy_text,
            open_data_folder,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            register_option_shortcut(&handle, false);
            #[cfg(target_os = "windows")]
            {
                let registered = handle.global_shortcut().register(main_shortcut).is_ok();
                state_for_setup.shortcut_registered.store(registered, Ordering::SeqCst);
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                if linux::display_session() == linux::DisplaySession::Wayland {
                    let p_app = handle.clone();
                    let r_app = handle.clone();
                    let reg_state = state_for_setup.clone();
                    linux::spawn_wayland_global_shortcuts(
                        move || {
                            let app_main = p_app.clone();
                            let _ = p_app.run_on_main_thread(move || on_shortcut_pressed(&app_main));
                        },
                        move || {
                            let app_main = r_app.clone();
                            let _ = r_app.run_on_main_thread(move || on_shortcut_released(&app_main));
                        },
                        move |ok| {
                            reg_state.shortcut_registered.store(ok, Ordering::SeqCst);
                        },
                    );
                } else {
                    let registered = handle.global_shortcut().register(main_shortcut).is_ok();
                    state_for_setup.shortcut_registered.store(registered, Ordering::SeqCst);
                }
                let sock_app = handle.clone();
                linux::spawn_control_listener(move || {
                    let app_main = sock_app.clone();
                    let _ = sock_app.run_on_main_thread(move || {
                        let s = app_main.state::<Arc<AppState>>().inner().clone();
                        let _ = s.gesture.lock().unwrap_or_else(|p| p.into_inner()).handle(DictationGestureEvent::Reset);
                        if s.recording.is_recording() {
                            stop_recording_and_transcribe(app_main.clone(), s);
                        } else {
                            let _ = begin_dictation(&app_main, &s, TriggerMode::Toggle);
                        }
                    });
                });
            }
            if take_startup_toggle() {
                let start_app = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    let s = start_app.state::<Arc<AppState>>().inner().clone();
                    let _ = begin_dictation(&start_app, &s, TriggerMode::Toggle);
                });
            }

            // Quiet 64x26 bottom-centered, click-through, non-activating indicator capsule.
            if app.get_webview_window("overlay").is_none() {
                let builder = WebviewWindowBuilder::new(
                    app,
                    "overlay",
                    WebviewUrl::App("index.html?window=overlay".into()),
                )
                .title("Afterquill")
                .inner_size(64.0, 26.0)
                .decorations(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .focused(false)
                .visible(false)
                .shadow(false)
                .transparent(true);
                let overlay = builder.build()?;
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

            // Tray menu: open, start/stop dictation, history, review, quit.
            let open_item = MenuItemBuilder::with_id("open", "Open Afterquill").build(app)?;
            let dictate_item = MenuItemBuilder::with_id("dictate", format!("Start Dictation  {MAIN_SHORTCUT_DISPLAY}")).build(app)?;
            let history_item = MenuItemBuilder::with_id("history", "Open History").build(app)?;
            let review_item = MenuItemBuilder::with_id("review", "Open Review").build(app)?;
            let separator = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItemBuilder::with_id("quit", "Quit Afterquill").build(app)?;
            *app.state::<Arc<AppState>>().tray_dictate_item.lock().unwrap_or_else(|p| p.into_inner()) = Some(dictate_item.clone());
            let menu = MenuBuilder::new(app)
                .items(&[&dictate_item, &open_item, &history_item, &review_item, &separator, &quit_item])
                .build()?;
            let mut tray = TrayIconBuilder::with_id("hewn-tray")
                .tooltip("Afterquill — Local-first dictation")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_main_window(app),
                    "history" => {
                        let _ = app.emit("hewn://navigate", "history");
                        show_main_window(app);
                    }
                    "review" => {
                        let _ = app.emit("hewn://navigate", "review");
                        show_main_window(app);
                    }
                    "dictate" => {
                        let state = app.state::<Arc<AppState>>().inner().clone();
                        let _ = state.gesture.lock().unwrap_or_else(|p| p.into_inner()).handle(DictationGestureEvent::Reset);
                        if state.recording.is_recording() {
                            stop_recording_and_transcribe(app.clone(), state);
                        } else {
                            let _ = begin_dictation(app, &state, TriggerMode::Toggle);
                        }
                    }
                    "quit" => {
                        let state = app.state::<Arc<AppState>>().inner().clone();
                        state.recording.cancel();
                        // Shutdown waits for the running transcription or loading model, so stop those first.
                        cancel_previous_session(&state);
                        state.helper_prepare_cancel.store(true, Ordering::SeqCst);
                        state.speech_helper.shutdown();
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
            target: None,
            mode: TriggerMode::Toggle,
            task: SpeechTask::Transcribe,
            output_mode: OutputMode::Plain,
            cancel: Arc::new(AtomicBool::new(false)),
            rewrite_cancel: None,
            delivery_claimed: false,
            release_at: None,
        }
    }

    #[test]
    fn failed_clipboard_write_returns_manual_only_without_retrying() {
        let mut attempts = 0usize;
        let res = try_clipboard_once_before_paste(|| -> Result<u64, String> {
            attempts += 1;
            Err("clipboard locked".into())
        });
        assert_eq!(attempts, 1, "automatic delivery must never retry a failed clipboard write");
        let (receipt, dispatched, dispatch_at) = res.expect_err("must return manual-only receipt");
        assert!(!dispatched);
        assert!(dispatch_at.is_none());
        assert_eq!(receipt.mode, ReceiptMode::ManualOnly);
        assert_eq!(receipt.outcome, "manualOnly");
        assert!(!receipt.copied_to_clipboard);
        assert!(!receipt.pasted);
        assert!(receipt.manual_paste_required);
        assert_eq!(receipt.reason, Some(FallbackReason::ClipboardUnavailable));

        // copy_once_receipt must also attempt the write exactly once on failure.
        let mut copy_attempts = 0usize;
        let (receipt2, _, _) = copy_once_receipt(FallbackReason::TargetChanged, None, || {
            copy_attempts += 1;
            Err("denied".into())
        });
        assert_eq!(copy_attempts, 1);
        assert_eq!(receipt2.mode, ReceiptMode::ManualOnly);
        assert!(!receipt2.copied_to_clipboard);
    }

    #[test]
    fn delivery_paste_gate_fails_closed_when_field_is_unverifiable_or_secure() {
        assert!(delivery_allows_synthetic_paste(FocusChange::Same, false, true, true));
        assert!(!delivery_allows_synthetic_paste(FocusChange::Same, false, true, false));
        assert!(!delivery_allows_synthetic_paste(FocusChange::Same, true, true, true));
        assert!(!delivery_allows_synthetic_paste(FocusChange::Same, false, false, true));
        assert!(!delivery_allows_synthetic_paste(FocusChange::TargetChanged, false, true, true));
        assert!(!delivery_allows_synthetic_paste(FocusChange::CaretMoved, false, true, true));
        assert!(!delivery_allows_synthetic_paste(FocusChange::Unknown, false, true, true));
    }

    #[test]
    fn startup_toggle_flag_is_consumed_once() {
        request_startup_toggle();
        assert!(take_startup_toggle());
        assert!(!take_startup_toggle());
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
