//! C ABI bridge exposing `hewn-core` and `hewn-runtime` to native macOS SwiftUI.
//!
//! All calls pass UTF-8 JSON and return `{"ok":true,"data":...}` or `{"ok":false,"error":"..."}`.
//! Every extern entrypoint catches panics so unwinding never crosses the FFI boundary.

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use hewn_core::diff::{assemble_rewrite, validate_rewrite, RewriteReview};
use hewn_core::glossary::Glossary;
use hewn_core::insertion::{
    confirmed_paste_clipboard_flags, expected_text_after_paste, unconfirmed_paste_clipboard_flags,
};
use hewn_core::lang::{restore_telugu_script, OutputMode, ScriptPreference, SpokenLanguage};
use hewn_core::packs::{ModelKind, VerifiedCatalog};
use hewn_core::prefs::{
    resolve_preferences, AppOverride, AppSettings, GlobalPreferences, ResolvedPreferences,
};
use hewn_core::render::{
    baseline_mappings, render_transcript, speech_quality_warnings, LexiconVersions, PackVersions,
    RecognitionMetadata, RenderInput, RenderResult, RenderStatus, SpeechPath,
};
use hewn_core::translate::{build_translation_prompt, TRANSLATE_DEADLINE_MS};
use hewn_core::rewrite::{build_rewrite_prompt, PromptTemplate, REWRITE_DEADLINE_MS};
use hewn_runtime::catalog::embedded_catalog;
use hewn_runtime::download::{fetch_catalog_model, DownloadProgress, DownloadService};
use hewn_runtime::models::{
    active_model_for, check_entry_compatibility, import_rewrite_model, import_speech_model,
    is_large_speech_model, list_installed, remove_model, rollback_model, speech_model_for,
    supports_english_translation, verify_model, InstalledModel, ENGLISH_TRANSLATION_MODEL_ID,
    LARGE_SPEECH_MODEL_ID,
};
use hewn_runtime::paths::HewnPaths;
use hewn_runtime::store::{
    append_history_entry, delete_history, delete_history_entry_report, load_app_settings,
    load_glossary, load_history_with_settings_report, load_overrides, load_preferences, now_unix,
    prune_history_by_retention, reset_app_override, save_app_settings, save_glossary,
    save_preferences, set_app_override,
};
use hewn_runtime::speech_helper::{
    transcribe_speech, WarmSpeechManager, HELPER_BIN, HELPER_IDLE_TIMEOUT, HELPER_PREPARE_TIMEOUT,
};
use hewn_runtime::temp::cleanup_stale_files;
use hewn_runtime::workers::{
    rewrite_with_llama, translate_with_llama, SpeechTask, TranscriptionOutput, WorkerError,
    WorkerStatus, LLAMA_BIN, LLAMA_FALLBACK_BIN, WHISPER_BIN,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const TRANSCRIBE_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenderArgs {
    text: String,
    #[serde(default)]
    app_id: Option<String>,
    #[serde(default)]
    spoken_language: Option<SpokenLanguage>,
    #[serde(default)]
    hi_script: Option<ScriptPreference>,
    #[serde(default)]
    kn_script: Option<ScriptPreference>,
    #[serde(default)]
    detected_language: Option<String>,
    #[serde(default)]
    preferences: Option<ResolvedPreferences>,
    #[serde(default)]
    task: Option<SpeechTask>,
    /// True when `text` came from the recognizer, so its reliability must be checked. Typed
    /// previews leave this off.
    #[serde(default)]
    speech: bool,
    /// Model that transcribed `text`, and whether the local translation model then translated it.
    #[serde(default)]
    model_id: Option<String>,
    #[serde(default)]
    text_translated: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscribeArgs {
    wav_path: String,
    language: SpokenLanguage,
    #[serde(default)]
    task: Option<SpeechTask>,
}

/// Validate that an explicitly requested speech task matches the resolved output mode.
/// A transcription can never be labeled as translated, and a translation task cannot run
/// under a non-translation mode.
fn resolve_render_task(
    requested: Option<SpeechTask>,
    output_mode: Option<OutputMode>,
) -> Result<SpeechTask, String> {
    match requested {
        Some(SpeechTask::TranslateToEnglish) => {
            if output_mode != Some(OutputMode::TranslateToEnglish) {
                return Err(
                    "Speech task translateToEnglish requires output mode translateToEnglish; refusing mismatched task/mode."
                        .into(),
                );
            }
            Ok(SpeechTask::TranslateToEnglish)
        }
        Some(SpeechTask::Transcribe) => {
            if output_mode == Some(OutputMode::TranslateToEnglish) {
                return Err(
                    "Output mode translateToEnglish requires speech task translateToEnglish; refusing to label a transcription as translated."
                        .into(),
                );
            }
            Ok(SpeechTask::Transcribe)
        }
        None => match output_mode {
            Some(OutputMode::TranslateToEnglish) => Ok(SpeechTask::TranslateToEnglish),
            _ => Ok(SpeechTask::Transcribe),
        },
    }
}

/// Apply the resolved explicit mode scripts atomically, while still honoring old per-call
/// script overrides (used for legacy callers and per-session Review script switching).
fn prepare_render_preferences(
    base: ResolvedPreferences,
    task: SpeechTask,
    spoken_language: Option<SpokenLanguage>,
    hi_script: Option<ScriptPreference>,
    kn_script: Option<ScriptPreference>,
) -> ResolvedPreferences {
    let mut prefs = base;
    if task != SpeechTask::TranslateToEnglish {
        if let Some(mode) = prefs.output_mode {
            let (hi, kn) = mode.scripts();
            if hi_script.is_none() {
                prefs.hi_script = hi;
            }
            if kn_script.is_none() {
                prefs.kn_script = kn;
            }
        }
    }
    if let Some(v) = spoken_language {
        prefs.spoken_language = v;
    }
    if let Some(v) = hi_script {
        prefs.hi_script = v;
    }
    if let Some(v) = kn_script {
        prefs.kn_script = v;
    }
    prefs
}

fn ensure_translation_model(task: SpeechTask, model: &InstalledModel) -> Result<(), String> {
    if task == SpeechTask::TranslateToEnglish && !supports_english_translation(model) {
        return Err(format!(
            "Translate to English is only supported with the curated {ENGLISH_TRANSLATION_MODEL_ID} speech model; installed model {} is transcription-only. Install {ENGLISH_TRANSLATION_MODEL_ID} in Local models or choose Plain transcription.",
            model.id
        ));
    }
    Ok(())
}

fn render_with_glossary(
    text: String,
    prefs: ResolvedPreferences,
    task: SpeechTask,
    detected_language: Option<String>,
    engine_hint: Option<SpokenLanguage>,
    glossary_terms: Vec<String>,
) -> RenderResult {
    let pack_versions = PackVersions::default();
    if task == SpeechTask::TranslateToEnglish {
        // One-pass Whisper translation returns one English stream with no source transcript.
        // It is a clean identity result over the returned English text: no native-script
        // mismatch warnings are invented from a source-language hint or detection label.
        return RenderResult {
            original: text.clone(),
            rendered: text.clone(),
            status: RenderStatus::Rendered,
            mappings: baseline_mappings(&text, &[]),
            warnings: Vec::new(),
            errors: Vec::new(),
            preferences: prefs,
            pack_versions,
            lexicon_versions: LexiconVersions::builtin(),
            automatic_insert_allowed: true,
            fallback_available: true,
        };
    }
    let mut input = RenderInput::new(text, prefs);
    input.metadata = RecognitionMetadata {
        detected_language,
        engine_hint,
        detection_unknown: false,
    };
    input.glossary_terms = glossary_terms;
    input.pack_versions = pack_versions;
    render_transcript(&input)
}

struct EventSink {
    ctx: usize,
    cb: Option<extern "C" fn(*mut c_void, *const c_char)>,
}

pub struct HewnHandle {
    paths: HewnPaths,
    worker_dir: Option<PathBuf>,
    download_service: DownloadService,
    download_cancel: Arc<AtomicBool>,
    worker_cancel: Arc<AtomicBool>,
    prepare_cancel: Arc<AtomicBool>,
    speech_helper: WarmSpeechManager,
    /// Serializes every history read-modify-write and history-affecting settings change.
    history_lock: Mutex<()>,
    /// Bumped on whole-history destructive operations (clear/disable/enable reset) so a queued
    /// append from before the operation can never resurrect deleted data.
    history_epoch: AtomicU64,
    /// Monotonic revision for ordering background UI updates against newer history snapshots.
    history_revision: AtomicU64,
    sink: Arc<Mutex<EventSink>>,
}

fn lock_history(handle: &HewnHandle) -> Result<MutexGuard<'_, ()>, String> {
    handle
        .history_lock
        .lock()
        .map_err(|_| "local history is unavailable (lock poisoned)".to_string())
}

fn bump_history_revision(handle: &HewnHandle) {
    handle.history_revision.fetch_add(1, Ordering::SeqCst);
}

fn worker_error_kind(error: &WorkerError) -> &'static str {
    match error {
        WorkerError::NotAvailable(_) => "unavailable",
        WorkerError::Spawn(_) => "spawn",
        WorkerError::Isolation(_) => "isolation",
        WorkerError::TimedOut => "timeout",
        WorkerError::Cancelled => "cancelled",
        WorkerError::Failed { .. } => "failed",
        WorkerError::TempFile(_) => "temp_file",
        WorkerError::InvalidOutput(_) => "invalid_output",
    }
}

impl HewnHandle {
    fn emit(&self, event: &str, payload: Value) {
        let sink = match self.sink.lock() {
            Ok(s) => s,
            Err(_) => return,
        };
        let Some(cb) = sink.cb else { return };
        let ctx = sink.ctx as *mut c_void;
        drop(sink);
        let msg = json!({ "event": event, "data": payload });
        if let Ok(cstr) = CString::new(msg.to_string()) {
            cb(ctx, cstr.as_ptr());
        }
    }

    fn find_worker(&self, binary_name: &str) -> Option<PathBuf> {
        let dir = self.worker_dir.as_ref()?;
        let candidate = dir.join(binary_name);
        if is_executable(&candidate) {
            Some(candidate)
        } else {
            None
        }
    }

    fn worker_status(&self) -> WorkerStatus {
        let whisper = self.find_worker(WHISPER_BIN);
        let llama = self
            .find_worker(LLAMA_BIN)
            .or_else(|| self.find_worker(LLAMA_FALLBACK_BIN));
        WorkerStatus {
            whisper_available: whisper.is_some(),
            llama_available: llama.is_some(),
            whisper_cli_path: whisper.map(|p| p.display().to_string()),
            llama_cli_path: llama.map(|p| p.display().to_string()),
        }
    }

    fn catalog(&self) -> Result<VerifiedCatalog, String> {
        embedded_catalog().map_err(|e| e.to_string())
    }
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn cstr_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok().map(|s| s.to_string())
}

fn to_c_string(s: String) -> *mut c_char {
    CString::new(s).unwrap_or_else(|_| CString::new("{\"ok\":false,\"error\":\"null byte in response\"}").unwrap()).into_raw()
}

fn ok_json(data: Value) -> *mut c_char {
    to_c_string(json!({ "ok": true, "data": data }).to_string())
}

fn err_json(msg: impl Into<String>) -> *mut c_char {
    to_c_string(json!({ "ok": false, "error": msg.into() }).to_string())
}

/// One finished dictation. `task` is what `text` really is: a failed translation comes back as a
/// transcription, so the words are never lost.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationOutput {
    text: String,
    detected_language: Option<String>,
    elapsed_ms: u64,
    model_id: String,
    task: SpeechTask,
    timings: hewn_runtime::workers::TranscriptionTimings,
    /// The transcript behind a translation made by the local translation model.
    #[serde(skip_serializing_if = "Option::is_none")]
    source_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation_error: Option<String>,
}

fn run_speech_model(
    handle: &HewnHandle,
    model: &InstalledModel,
    wav: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
) -> Result<TranscriptionOutput, String> {
    let whisper_cli = handle
        .find_worker(WHISPER_BIN)
        .ok_or_else(|| "Bundled whisper-cli worker is missing".to_string())?;
    let model_path = model.primary_path(&handle.paths).map_err(|e| e.to_string())?;
    let settings = load_app_settings(&handle.paths).unwrap_or_default();
    let helper_bin = settings.warm_speech_helper.then(|| handle.find_worker(HELPER_BIN)).flatten();
    transcribe_speech(
        &whisper_cli,
        helper_bin.as_deref(),
        helper_bin.is_some().then_some(&handle.speech_helper),
        &model.id,
        &model_path,
        wav,
        language,
        task,
        Duration::from_secs(TRANSCRIBE_TIMEOUT_SECS),
        &handle.worker_cancel,
    )
    .map_err(|e| e.to_string())
}

fn transcribe_dictation(
    handle: &HewnHandle,
    wav: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
) -> Result<DictationOutput, String> {
    let mut model = speech_model_for(&handle.paths, language)
        .ok_or("No local speech model is installed. Download or import one in Local models.")?;
    let can_translate_text = active_model_for(&handle.paths, ModelKind::Translate).is_some();
    // Whisper's own English is weak for some languages. Transcribe those, then translate the text.
    // The small model's transcripts of them are too rough to translate.
    let translate_after = |spoken: SpokenLanguage, model: &InstalledModel| {
        task == SpeechTask::TranslateToEnglish
            && can_translate_text
            && is_large_speech_model(model)
            && !spoken.large_translation_is_reliable()
    };
    let mut speech_task = if translate_after(language, &model) { SpeechTask::Transcribe } else { task };
    ensure_translation_model(speech_task, &model)?;
    let mut output = run_speech_model(handle, &model, wav, language, speech_task)?;

    if language == SpokenLanguage::Auto && !is_large_speech_model(&model) {
        // Auto starts on the fast model. Repeat with the large one when it hears a language it
        // is bad at, and let the large model detect the language again.
        let heard = output.detected_language.as_deref().and_then(SpokenLanguage::from_bcp47);
        let better = heard
            .and_then(|heard| speech_model_for(&handle.paths, heard))
            .filter(is_large_speech_model);
        if let (Some(heard), Some(large)) = (heard, better) {
            speech_task = if translate_after(heard, &large) { SpeechTask::Transcribe } else { task };
            output = run_speech_model(handle, &large, wav, language, speech_task)?;
            model = large;
        }
    }

    let spoken = match language {
        SpokenLanguage::Auto => output
            .detected_language
            .as_deref()
            .and_then(SpokenLanguage::from_bcp47)
            .unwrap_or(SpokenLanguage::Auto),
        chosen => chosen,
    };
    if spoken == SpokenLanguage::Te && speech_task == SpeechTask::Transcribe {
        output.text = restore_telugu_script(&output.text);
    }
    let mut result = DictationOutput {
        text: output.text,
        detected_language: output.detected_language,
        elapsed_ms: output.elapsed_ms,
        model_id: model.id,
        task,
        timings: output.timings,
        source_text: None,
        translation_error: None,
    };
    if speech_task != task && spoken != SpokenLanguage::En {
        let started = std::time::Instant::now();
        match translate_text(handle, &result.text, spoken, SpokenLanguage::En) {
            Ok(english) => result.source_text = Some(std::mem::replace(&mut result.text, english)),
            Err(WorkerError::Cancelled) => return Err(WorkerError::Cancelled.to_string()),
            Err(error) => {
                result.task = SpeechTask::Transcribe;
                result.translation_error = Some(error.to_string());
            }
        }
        result.elapsed_ms += started.elapsed().as_millis() as u64;
    }
    Ok(result)
}

fn translate_text(
    handle: &HewnHandle,
    text: &str,
    source: SpokenLanguage,
    target: SpokenLanguage,
) -> Result<String, WorkerError> {
    let model = active_model_for(&handle.paths, ModelKind::Translate).ok_or_else(|| {
        WorkerError::NotAvailable("the local translation model; download it in Local models".into())
    })?;
    let model_path = model
        .primary_path(&handle.paths)
        .map_err(|e| WorkerError::NotAvailable(e.to_string()))?;
    let llama_cli = handle
        .find_worker(LLAMA_BIN)
        .or_else(|| handle.find_worker(LLAMA_FALLBACK_BIN))
        .ok_or_else(|| WorkerError::NotAvailable(LLAMA_BIN.into()))?;
    let glossary = load_glossary(&handle.paths).unwrap_or_default();
    // Only terms that occur here; a long list would crowd out a small model's instructions.
    let terms: Vec<String> = glossary
        .entries
        .into_iter()
        .map(|e| e.term)
        .filter(|term| !term.trim().is_empty() && text.contains(term.trim()))
        .collect();
    let prompt = build_translation_prompt(text, source, target, &terms)
        .map_err(|e| WorkerError::InvalidOutput(e.to_string()))?;
    let _ = handle.paths.ensure();
    translate_with_llama(
        &llama_cli,
        &model_path,
        &prompt,
        target,
        &handle.paths.tmp_dir(),
        Duration::from_millis(TRANSLATE_DEADLINE_MS),
        &handle.worker_cancel,
    )
}

fn dispatch(handle: &HewnHandle, method: &str, args: Value) -> Result<Value, String> {
    match method {
        "bootstrap" => {
            let _ = handle.paths.ensure();
            let _ = cleanup_stale_files(&handle.paths.tmp_dir());
            let prefs = load_preferences(&handle.paths).unwrap_or_default();
            let overrides = load_overrides(&handle.paths).unwrap_or_default();
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            let glossary = load_glossary(&handle.paths).unwrap_or_default();
            let history = {
                let _guard = lock_history(handle)?;
                match load_history_with_settings_report(&handle.paths, &settings, now_unix()) {
                    Ok((entries, changed)) => {
                        if changed {
                            bump_history_revision(handle);
                        }
                        entries
                    }
                    Err(_) => Vec::new(),
                }
            };
            let catalog = handle.catalog()?;
            let installed = list_installed(&handle.paths);
            let workers = handle.worker_status();
            let compat: serde_json::Map<String, Value> = catalog
                .catalog
                .models
                .iter()
                .map(|m| {
                    let v = match check_entry_compatibility(m) {
                        Ok(()) => json!({ "compatible": true }),
                        Err(e) => json!({ "compatible": false, "reason": e.to_string() }),
                    };
                    (m.id.clone(), v)
                })
                .collect();

            Ok(json!({
                "version": hewn_core::APP_VERSION,
                "dataDir": handle.paths.root.display().to_string(),
                "tmpDir": handle.paths.tmp_dir().display().to_string(),
                "preferences": prefs,
                "overrides": overrides,
                "appSettings": settings,
                "glossary": glossary,
                "history": history,
                "catalog": {
                    "keyId": catalog.key_id,
                    "sequence": catalog.catalog.sequence,
                    "models": catalog.catalog.models,
                    "languagePacks": catalog.catalog.language_packs,
                    "compatibility": compat,
                },
                "installedModels": installed,
                "workerStatus": workers,
            }))
        }

        "save_preferences" => {
            let prefs: GlobalPreferences = serde_json::from_value(args).map_err(|e| e.to_string())?;
            save_preferences(&handle.paths, &prefs).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(prefs).map_err(|e| e.to_string())?)
        }

        "save_app_settings" => {
            let mut settings: AppSettings = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let _history_guard = lock_history(handle)?;
            let previous = load_app_settings(&handle.paths).unwrap_or_default();
            // Any fresh opt-in (off -> on) defaults to seven-day retention, even for callers
            // that do not explicitly set historyRetention. Existing opted-in records without
            // an explicit choice remain legacy KeepAll.
            if !previous.save_history
                && settings.save_history
                && settings.history_retention.is_none()
            {
                settings.history_retention = Some(hewn_core::prefs::HistoryRetention::SevenDays);
            }
            let was_enabled = previous.save_history;
            let now_enabled = settings.save_history;
            let retention_changed = was_enabled
                && now_enabled
                && previous.effective_history_retention() != settings.effective_history_retention();
            if was_enabled && !now_enabled {
                // Turning history off must delete the file and surface delete errors instead of
                // silently leaving deleted-intent data behind or allowing a queued append to land.
                save_app_settings(&handle.paths, &settings).map_err(|e| e.to_string())?;
                if let Err(error) = delete_history(&handle.paths) {
                    let _ = save_app_settings(&handle.paths, &previous);
                    return Err(format!(
                        "could not delete local history when disabling: {error}"
                    ));
                }
                handle.history_epoch.fetch_add(1, Ordering::SeqCst);
                bump_history_revision(handle);
            } else if !was_enabled && now_enabled {
                // Fresh opt-in starts clean and cannot pick up stale or queued pre-consent data.
                if let Err(error) = delete_history(&handle.paths) {
                    return Err(format!(
                        "could not clear stale local history when enabling: {error}"
                    ));
                }
                save_app_settings(&handle.paths, &settings).map_err(|e| e.to_string())?;
                handle.history_epoch.fetch_add(1, Ordering::SeqCst);
                bump_history_revision(handle);
            } else if retention_changed {
                save_app_settings(&handle.paths, &settings).map_err(|e| e.to_string())?;
                match prune_history_by_retention(&handle.paths, &settings, now_unix()) {
                    Ok(removed) => {
                        if removed > 0 {
                            bump_history_revision(handle);
                        }
                    }
                    Err(error) => {
                        let _ = save_app_settings(&handle.paths, &previous);
                        return Err(format!("could not apply history retention: {error}"));
                    }
                }
            } else {
                // Non-history setting changes must not touch or race the history files.
                save_app_settings(&handle.paths, &settings).map_err(|e| e.to_string())?;
            }
            if !settings.warm_speech_helper {
                handle.speech_helper.release();
            }
            Ok(serde_json::to_value(settings).map_err(|e| e.to_string())?)
        }

        "set_app_override" => {
            let app_override: AppOverride = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let map = set_app_override(
                &handle.paths,
                &app_override.app_id,
                app_override.app_name,
                app_override.values,
            )
            .map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(map).map_err(|e| e.to_string())?)
        }

        "reset_app_override" => {
            let app_id = args
                .get("appId")
                .and_then(Value::as_str)
                .ok_or("missing appId")?;
            let map = reset_app_override(&handle.paths, app_id).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(map).map_err(|e| e.to_string())?)
        }

        "save_glossary" => {
            let glossary: Glossary = serde_json::from_value(args).map_err(|e| e.to_string())?;
            glossary.validate().map_err(|e| e.to_string())?;
            save_glossary(&handle.paths, &glossary).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(glossary).map_err(|e| e.to_string())?)
        }

        "history_epoch" => Ok(json!({
            "epoch": handle.history_epoch.load(Ordering::SeqCst),
        })),

        "history_state" => {
            let _guard = lock_history(handle)?;
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            let (entries, changed) =
                load_history_with_settings_report(&handle.paths, &settings, now_unix())
                    .map_err(|e| e.to_string())?;
            if changed {
                bump_history_revision(handle);
            }
            Ok(json!({
                "revision": handle.history_revision.load(Ordering::SeqCst),
                "epoch": handle.history_epoch.load(Ordering::SeqCst),
                "entries": entries,
            }))
        }

        "list_history" => {
            let _guard = lock_history(handle)?;
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            let (entries, changed) =
                load_history_with_settings_report(&handle.paths, &settings, now_unix())
                    .map_err(|e| e.to_string())?;
            if changed {
                bump_history_revision(handle);
            }
            Ok(serde_json::to_value(entries).map_err(|e| e.to_string())?)
        }

        "append_history" => {
            let _guard = lock_history(handle)?;
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            if !settings.save_history {
                return Ok(json!([]));
            }
            if let Some(epoch) = args.get("epoch").and_then(Value::as_u64) {
                if epoch != handle.history_epoch.load(Ordering::SeqCst) {
                    // The history was cleared or disabled after this append was queued.
                    // Drop the stale write and return the current stored state.
                    let (entries, changed) = load_history_with_settings_report(
                        &handle.paths,
                        &settings,
                        now_unix(),
                    )
                    .map_err(|e| e.to_string())?;
                    if changed {
                        bump_history_revision(handle);
                    }
                    return Ok(serde_json::to_value(entries).map_err(|e| e.to_string())?);
                }
            }
            let text = args.get("text").and_then(Value::as_str).unwrap_or("");
            if text.trim().is_empty() {
                let (entries, changed) =
                    load_history_with_settings_report(&handle.paths, &settings, now_unix())
                        .map_err(|e| e.to_string())?;
                if changed {
                    bump_history_revision(handle);
                }
                return Ok(serde_json::to_value(entries).map_err(|e| e.to_string())?);
            }
            let app_name = args.get("appName").and_then(Value::as_str).map(|s| s.to_string());
            let entries = append_history_entry(
                &handle.paths,
                &settings,
                text,
                app_name,
                now_unix(),
            )
            .map_err(|e| e.to_string())?;
            bump_history_revision(handle);
            Ok(serde_json::to_value(entries).map_err(|e| e.to_string())?)
        }

        "delete_history_entry" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or("missing history entry id")?;
            let _guard = lock_history(handle)?;
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            let (entries, changed) =
                delete_history_entry_report(&handle.paths, id).map_err(|e| e.to_string())?;
            if changed {
                bump_history_revision(handle);
            }
            let visible = if settings.save_history { entries } else { Vec::new() };
            Ok(serde_json::to_value(visible).map_err(|e| e.to_string())?)
        }

        "clear_history" => {
            let _guard = lock_history(handle)?;
            delete_history(&handle.paths)
                .map_err(|e| format!("could not clear local history: {e}"))?;
            handle.history_epoch.fetch_add(1, Ordering::SeqCst);
            bump_history_revision(handle);
            Ok(json!([]))
        }

        "resolve_prefs" => {
            let app_id = args.get("appId").and_then(Value::as_str);
            let global = load_preferences(&handle.paths).unwrap_or_default();
            let overrides = load_overrides(&handle.paths).unwrap_or_default();
            let resolved = resolve_preferences(&global, &overrides, app_id);
            Ok(serde_json::to_value(resolved).map_err(|e| e.to_string())?)
        }

        "render" => {
            let req: RenderArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let base = match req.preferences.clone() {
                Some(snapshot) => snapshot,
                None => {
                    let global = load_preferences(&handle.paths).unwrap_or_default();
                    let overrides = load_overrides(&handle.paths).unwrap_or_default();
                    resolve_preferences(&global, &overrides, req.app_id.as_deref())
                }
            };
            let task = resolve_render_task(req.task, base.output_mode)?;
            let prefs = prepare_render_preferences(
                base,
                task,
                req.spoken_language,
                req.hi_script,
                req.kn_script,
            );
            let glossary = load_glossary(&handle.paths).unwrap_or_default();
            let terms: Vec<String> = glossary.entries.into_iter().map(|e| e.term).collect();
            let speech_warnings = if req.speech {
                let large_model = req.model_id.as_deref() == Some(LARGE_SPEECH_MODEL_ID);
                let path = match task {
                    SpeechTask::Transcribe => SpeechPath::Transcribed { large_model },
                    SpeechTask::TranslateToEnglish if req.text_translated => SpeechPath::TextTranslated,
                    SpeechTask::TranslateToEnglish => SpeechPath::WhisperTranslated { large_model },
                };
                speech_quality_warnings(
                    &req.text,
                    prefs.spoken_language,
                    req.detected_language.as_deref(),
                    path,
                )
            } else {
                Vec::new()
            };
            let mut result = render_with_glossary(
                req.text,
                prefs,
                task,
                req.detected_language,
                req.spoken_language,
                terms,
            );
            result.add_review_warnings(speech_warnings);
            Ok(serde_json::to_value(result).map_err(|e| e.to_string())?)
        }

        "prepare_transcription" => {
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            if !settings.warm_speech_helper {
                return Ok(json!({ "prepared": false, "worker": "cli", "reason": "disabled" }));
            }
            let Some(helper_bin) = handle.find_worker(HELPER_BIN) else {
                return Ok(json!({ "prepared": false, "worker": "cli", "reason": "unavailable" }));
            };
            let language = match args.get("language") {
                Some(value) => serde_json::from_value(value.clone()).map_err(|e| e.to_string())?,
                None => SpokenLanguage::Auto,
            };
            let Some(model) = speech_model_for(&handle.paths, language) else {
                return Ok(json!({ "prepared": false, "worker": "cli", "reason": "no_model" }));
            };
            let Ok(model_path) = model.primary_path(&handle.paths) else {
                return Ok(json!({ "prepared": false, "worker": "cli", "reason": "model_unavailable" }));
            };
            handle.prepare_cancel.store(false, Ordering::SeqCst);
            match handle.speech_helper.prepare(
                &helper_bin,
                &model.id,
                &model_path,
                HELPER_PREPARE_TIMEOUT,
                &handle.prepare_cancel,
            ) {
                Ok(report) => Ok(json!({
                    "prepared": true,
                    "worker": "helper",
                    "warm": report.warm,
                    "queueMs": report.queue_ms,
                    "launchMs": report.launch_ms,
                    "modelLoadMs": report.model_load_ms,
                })),
                Err(error) => Ok(json!({
                    "prepared": false,
                    "worker": "cli",
                    "reason": worker_error_kind(&error),
                })),
            }
        }

        "release_speech_helper" => {
            let released = handle.speech_helper.release();
            Ok(json!({ "released": released }))
        }

        "transcribe_wav" => {
            let req: TranscribeArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let task = req.task.unwrap_or_default();
            handle.worker_cancel.store(false, Ordering::SeqCst);
            let result = transcribe_dictation(handle, Path::new(&req.wav_path), req.language, task)?;
            Ok(serde_json::to_value(result).map_err(|e| e.to_string())?)
        }

        "translate_text" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct TranslateArgs {
                text: String,
                source: SpokenLanguage,
                target: SpokenLanguage,
            }
            let req: TranslateArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            handle.worker_cancel.store(false, Ordering::SeqCst);
            let text = translate_text(handle, &req.text, req.source, req.target).map_err(|e| e.to_string())?;
            Ok(json!({ "text": text }))
        }

        "rewrite_text" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct RewriteArgs {
                rendered_text: String,
                preferences: ResolvedPreferences,
            }
            let req: RewriteArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let llama_cli = handle
                .find_worker(LLAMA_BIN)
                .or_else(|| handle.find_worker(LLAMA_FALLBACK_BIN))
                .ok_or_else(|| "Bundled llama-completion worker is missing".to_string())?;
            let model = active_model_for(&handle.paths, ModelKind::Rewrite)
                .ok_or_else(|| "No local rewrite model is installed".to_string())?;
            let model_path = model.primary_path(&handle.paths).map_err(|e| e.to_string())?;
            let template = model.prompt_template().unwrap_or(PromptTemplate::ChatMl);
            let glossary = load_glossary(&handle.paths).unwrap_or_default();
            let protected_terms: Vec<String> = glossary.entries.into_iter().map(|e| e.term).collect();

            let prompt = build_rewrite_prompt(&req.rendered_text, &req.preferences, &protected_terms)
                .map_err(|e| e.to_string())?;
            handle.worker_cancel.store(false, Ordering::SeqCst);
            let _ = handle.paths.ensure();
            let rewrite = rewrite_with_llama(
                &llama_cli,
                &model_path,
                &prompt,
                template,
                &handle.paths.tmp_dir(),
                Duration::from_millis(REWRITE_DEADLINE_MS),
                &handle.worker_cancel,
            )
            .map_err(|e| e.to_string())?;
            let review = validate_rewrite(&req.rendered_text, &rewrite, &req.preferences, &protected_terms);
            Ok(serde_json::to_value(review).map_err(|e| e.to_string())?)
        }

        "validate_rewrite" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct ValidateArgs {
                rendered_text: String,
                rewrite_text: String,
                preferences: ResolvedPreferences,
            }
            let req: ValidateArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let glossary = load_glossary(&handle.paths).unwrap_or_default();
            let protected_terms: Vec<String> = glossary.entries.into_iter().map(|e| e.term).collect();
            let review = validate_rewrite(&req.rendered_text, &req.rewrite_text, &req.preferences, &protected_terms);
            Ok(serde_json::to_value(review).map_err(|e| e.to_string())?)
        }

        "assemble_rewrite" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct AssembleArgs {
                review: RewriteReview,
                accepted_hunk_ids: Vec<usize>,
            }
            let req: AssembleArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let text = assemble_rewrite(&req.review, &req.accepted_hunk_ids);
            Ok(json!({ "text": text }))
        }

        "insertion_expected_text" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct ExpectedArgs {
                baseline: String,
                selection_start: usize,
                selection_length: usize,
                inserted: String,
            }
            let req: ExpectedArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let expected = expected_text_after_paste(
                &req.baseline,
                (req.selection_start as i64, req.selection_length as i64),
                &req.inserted,
            );
            Ok(json!({ "expected": expected }))
        }

        "insertion_flags" => {
            let confirmed = args.get("confirmed").and_then(Value::as_bool).unwrap_or(false);
            let on_clipboard = args.get("onClipboard").and_then(Value::as_bool).unwrap_or(false);
            let flags = if confirmed {
                confirmed_paste_clipboard_flags(on_clipboard)
            } else {
                unconfirmed_paste_clipboard_flags(on_clipboard)
            };
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            struct FlagsOut {
                copied_to_clipboard: bool,
                manual_paste_required: bool,
            }
            Ok(serde_json::to_value(FlagsOut {
                copied_to_clipboard: flags.copied_to_clipboard,
                manual_paste_required: flags.manual_paste_required,
            })
            .map_err(|e| e.to_string())?)
        }

        "download_model" => {
            let model_id = args
                .get("modelId")
                .and_then(Value::as_str)
                .ok_or("missing modelId")?;
            let catalog = handle.catalog()?;
            let entry = catalog
                .catalog
                .models
                .iter()
                .find(|m| m.id == model_id)
                .cloned()
                .ok_or_else(|| format!("unknown catalog model: {model_id}"))?;
            let sequence = catalog.catalog.sequence;
            let job_id = format!("dl-{model_id}-{}", now_unix());
            handle.download_cancel.store(false, Ordering::SeqCst);

            let mut progress_cb = |progress: DownloadProgress| {
                if let Ok(val) = serde_json::to_value(&progress) {
                    handle.emit("downloadProgress", val);
                }
            };
            let installed = fetch_catalog_model(
                &handle.paths,
                &entry,
                sequence,
                &handle.download_service,
                &job_id,
                &mut progress_cb,
                &handle.download_cancel,
            )
            .map_err(|e| e.to_string())?;
            handle.speech_helper.release();
            Ok(json!({
                "installed": installed,
                "installedModels": list_installed(&handle.paths),
            }))
        }

        "import_model" => {
            let kind = args.get("kind").and_then(Value::as_str).ok_or("missing kind")?;
            let path = args.get("path").and_then(Value::as_str).ok_or("missing path")?;
            let name = args.get("name").and_then(Value::as_str);
            let installed = match kind {
                "speech" => import_speech_model(&handle.paths, Path::new(path), name),
                "rewrite" => import_rewrite_model(&handle.paths, Path::new(path), name),
                other => return Err(format!("unsupported model kind: {other}")),
            }
            .map_err(|e| e.to_string())?;
            handle.speech_helper.release();
            Ok(json!({
                "installed": installed,
                "installedModels": list_installed(&handle.paths),
            }))
        }

        "verify_model" => {
            let model_id = args.get("modelId").and_then(Value::as_str).ok_or("missing modelId")?;
            let verified = verify_model(&handle.paths, model_id).map_err(|e| e.to_string())?;
            Ok(json!({
                "verified": verified,
                "installedModels": list_installed(&handle.paths),
            }))
        }

        "rollback_model" => {
            let model_id = args.get("modelId").and_then(Value::as_str).ok_or("missing modelId")?;
            let rolled = rollback_model(&handle.paths, model_id).map_err(|e| e.to_string())?;
            handle.speech_helper.release();
            Ok(json!({
                "rolledBack": rolled,
                "installedModels": list_installed(&handle.paths),
            }))
        }

        "remove_model" => {
            let model_id = args.get("modelId").and_then(Value::as_str).ok_or("missing modelId")?;
            remove_model(&handle.paths, model_id).map_err(|e| e.to_string())?;
            handle.speech_helper.release();
            Ok(json!({ "installedModels": list_installed(&handle.paths) }))
        }

        "list_models" => Ok(json!({ "installedModels": list_installed(&handle.paths) })),

        "cleanup_temp" => {
            let removed = cleanup_stale_files(&handle.paths.tmp_dir());
            Ok(json!({ "removed": removed }))
        }

        other => Err(format!("unknown method: {other}")),
    }
}

#[no_mangle]
pub extern "C" fn hewn_version() -> *mut c_char {
    to_c_string(hewn_core::APP_VERSION.to_string())
}

#[no_mangle]
pub extern "C" fn hewn_init(data_dir: *const c_char, worker_dir: *const c_char) -> *mut HewnHandle {
    let res = catch_unwind(|| {
        let paths = match cstr_to_string(data_dir).filter(|s| !s.is_empty()) {
            Some(dir) => HewnPaths::new(dir),
            None => HewnPaths::default_paths(),
        };
        let _ = paths.ensure();
        let worker_dir = cstr_to_string(worker_dir)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let handle = Box::new(HewnHandle {
            paths,
            worker_dir,
            download_service: DownloadService::approved(),
            download_cancel: Arc::new(AtomicBool::new(false)),
            worker_cancel: Arc::new(AtomicBool::new(false)),
            prepare_cancel: Arc::new(AtomicBool::new(false)),
            speech_helper: WarmSpeechManager::new(HELPER_IDLE_TIMEOUT),
            history_lock: Mutex::new(()),
            history_epoch: AtomicU64::new(0),
            history_revision: AtomicU64::new(0),
            sink: Arc::new(Mutex::new(EventSink { ctx: 0, cb: None })),
        });
        Box::into_raw(handle)
    });
    res.unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn hewn_destroy(handle: *mut HewnHandle) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let boxed = unsafe { Box::from_raw(handle) };
        boxed.download_cancel.store(true, Ordering::SeqCst);
        boxed.worker_cancel.store(true, Ordering::SeqCst);
        boxed.prepare_cancel.store(true, Ordering::SeqCst);
        boxed.speech_helper.shutdown();
        if let Ok(mut sink) = boxed.sink.lock() {
            sink.cb = None;
        };
    }));
}

#[no_mangle]
pub extern "C" fn hewn_set_event_callback(
    handle: *mut HewnHandle,
    ctx: *mut c_void,
    cb: Option<extern "C" fn(*mut c_void, *const c_char)>,
) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let h = unsafe { &*handle };
        if let Ok(mut sink) = h.sink.lock() {
            sink.ctx = ctx as usize;
            sink.cb = cb;
        }
    }));
}

#[no_mangle]
pub extern "C" fn hewn_call(
    handle: *mut HewnHandle,
    method: *const c_char,
    args_json: *const c_char,
) -> *mut c_char {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return err_json("handle is null");
        }
        let Some(method) = cstr_to_string(method) else {
            return err_json("invalid method string");
        };
        let args: Value = match cstr_to_string(args_json) {
            Some(s) if !s.trim().is_empty() => match serde_json::from_str(&s) {
                Ok(v) => v,
                Err(e) => return err_json(format!("invalid args JSON: {e}")),
            },
            _ => Value::Object(Default::default()),
        };
        let h = unsafe { &*handle };
        match dispatch(h, &method, args) {
            Ok(data) => ok_json(data),
            Err(err) => err_json(err),
        }
    }));
    res.unwrap_or_else(|_| err_json("internal panic inside hewn-ffi"))
}

#[no_mangle]
pub extern "C" fn hewn_cancel_download(handle: *mut HewnHandle) {
    if handle.is_null() {
        return;
    }
    let h = unsafe { &*handle };
    h.download_cancel.store(true, Ordering::SeqCst);
}

#[no_mangle]
pub extern "C" fn hewn_cancel_worker(handle: *mut HewnHandle) {
    if handle.is_null() {
        return;
    }
    let h = unsafe { &*handle };
    h.worker_cancel.store(true, Ordering::SeqCst);
    h.prepare_cancel.store(true, Ordering::SeqCst);
}

#[no_mangle]
pub extern "C" fn hewn_free_string(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        let _ = CString::from_raw(ptr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hewn_core::prefs::AppOverrideMap;
    use hewn_core::render::MappingKind;
    use hewn_core::ScriptPreference;

    fn resolved(mode: OutputMode) -> ResolvedPreferences {
        let mut global = GlobalPreferences::default();
        global.output_mode = Some(mode);
        let overrides = AppOverrideMap::new();
        resolve_preferences(&global, &overrides, None)
    }

    fn legacy_resolved(hi: ScriptPreference, kn: ScriptPreference) -> ResolvedPreferences {
        ResolvedPreferences::global(&GlobalPreferences::new(
            SpokenLanguage::Auto,
            hi,
            kn,
        ))
    }

    #[test]
    fn task_mode_mismatches_are_rejected() {
        assert!(resolve_render_task(Some(SpeechTask::TranslateToEnglish), Some(OutputMode::Hinglish)).is_err());
        assert!(resolve_render_task(Some(SpeechTask::TranslateToEnglish), Some(OutputMode::Plain)).is_err());
        assert!(resolve_render_task(Some(SpeechTask::TranslateToEnglish), None).is_err());
        let err = resolve_render_task(Some(SpeechTask::Transcribe), Some(OutputMode::TranslateToEnglish)).unwrap_err();
        assert!(err.to_lowercase().contains("translated"), "{err}");
        assert_eq!(
            resolve_render_task(Some(SpeechTask::TranslateToEnglish), Some(OutputMode::TranslateToEnglish)).unwrap(),
            SpeechTask::TranslateToEnglish
        );
        assert_eq!(
            resolve_render_task(Some(SpeechTask::Transcribe), Some(OutputMode::Hinglish)).unwrap(),
            SpeechTask::Transcribe
        );
        assert_eq!(resolve_render_task(None, Some(OutputMode::TranslateToEnglish)).unwrap(), SpeechTask::TranslateToEnglish);
        assert_eq!(resolve_render_task(None, Some(OutputMode::Plain)).unwrap(), SpeechTask::Transcribe);
        assert_eq!(resolve_render_task(None, None).unwrap(), SpeechTask::Transcribe);
    }

    #[test]
    fn translation_returns_clean_identity_mapping_even_with_hi_hints() {
        let prefs = resolved(OutputMode::TranslateToEnglish);
        assert_eq!(prefs.output_mode, Some(OutputMode::TranslateToEnglish));
        let result = render_with_glossary(
            "Hello from the local model.".into(),
            prefs,
            SpeechTask::TranslateToEnglish,
            Some("hi".into()),
            Some(SpokenLanguage::Hi),
            vec!["Hello".into()],
        );
        assert_eq!(result.original, "Hello from the local model.");
        assert_eq!(result.rendered, result.original);
        assert_eq!(result.status, RenderStatus::Rendered);
        assert!(result.errors.is_empty());
        assert!(result.warnings.is_empty(), "translation must not invent native-script warnings: {:?}", result.warnings);
        assert!(result.automatic_insert_allowed);
        assert!(result.fallback_available);
        assert_eq!(result.preferences.output_mode, Some(OutputMode::TranslateToEnglish));
        assert!(!result.mappings.is_empty());
        for m in &result.mappings {
            assert_eq!(&result.original[m.source_start..m.source_end], m.source_text);
            assert_eq!(&result.rendered[m.output_start..m.output_end], m.output_text);
        }
    }

    #[test]
    fn hinglish_render_matches_fixture_and_preserves_protected_spans() {
        let prefs = resolved(OutputMode::Hinglish);
        assert_eq!(prefs.hi_script, ScriptPreference::Romanized);
        assert_eq!(prefs.kn_script, ScriptPreference::Native);
        let text = "भाई कल meeting है, send PR_42 to https://example.com at 5:30.";
        let result = render_with_glossary(
            text.into(),
            prefs,
            SpeechTask::Transcribe,
            None,
            None,
            Vec::new(),
        );
        assert_eq!(result.status, RenderStatus::Rendered, "{:?}", result.errors);
        assert_eq!(
            result.rendered,
            "bhai kal meeting hai, send PR_42 to https://example.com at 5:30."
        );
        let protected: Vec<&str> = result
            .mappings
            .iter()
            .filter(|m| m.kind == MappingKind::Protected)
            .map(|m| m.source_text.as_str())
            .collect();
        for expected in ["PR_42", "https://example.com", "5:30"] {
            assert!(protected.contains(&expected), "missing protected {expected}: {protected:?}");
        }
        for expected in ["PR_42", "https://example.com", "5:30"] {
            assert!(result.rendered.contains(expected));
        }
    }

    #[test]
    fn french_and_spanish_accents_are_retained() {
        for (text, expected) in [("déjà, ça", "déjà, ça"), ("sí, mañana", "sí, mañana")] {
            let result = render_with_glossary(
                text.into(),
                resolved(OutputMode::Plain),
                SpeechTask::Transcribe,
                None,
                None,
                Vec::new(),
            );
            assert_eq!(result.status, RenderStatus::Rendered);
            assert_eq!(result.rendered, expected);
            assert!(result.warnings.is_empty(), "{:?}", result.warnings);
            let legacy = render_with_glossary(
                text.into(),
                legacy_resolved(ScriptPreference::Romanized, ScriptPreference::Native),
                SpeechTask::Transcribe,
                None,
                None,
                Vec::new(),
            );
            assert_eq!(legacy.rendered, expected);
            assert_eq!(legacy.status, RenderStatus::Rendered);
        }
    }

    #[test]
    fn prepared_preferences_apply_mode_atomically_but_allow_explicit_script_override() {
        let mut base = resolved(OutputMode::Hinglish);
        base.hi_script = ScriptPreference::Native; // simulate stale/conflicting legacy field
        let hinglish = prepare_render_preferences(base.clone(), SpeechTask::Transcribe, None, None, None);
        assert_eq!(hinglish.hi_script, ScriptPreference::Romanized);
        assert_eq!(hinglish.kn_script, ScriptPreference::Native);

        let session_switched = prepare_render_preferences(
            base,
            SpeechTask::Transcribe,
            Some(SpokenLanguage::Fr),
            Some(ScriptPreference::Native),
            Some(ScriptPreference::Native),
        );
        assert_eq!(session_switched.spoken_language, SpokenLanguage::Fr);
        assert_eq!(session_switched.hi_script, ScriptPreference::Native);
        assert_eq!(session_switched.kn_script, ScriptPreference::Native);
    }

    fn fake_model(id: &str, source: hewn_runtime::models::ModelSource) -> InstalledModel {
        use hewn_runtime::models::InstalledFile;
        InstalledModel {
            id: id.into(),
            kind: ModelKind::Speech,
            display_name: "Fake speech".into(),
            model_version: "1".into(),
            source,
            runtime: "whisper-cli".into(),
            prompt_template: None,
            installed_at_unix: 1,
            verified_at_unix: None,
            manifest_sequence: None,
            files: vec![InstalledFile {
                install_name: "m.bin".into(),
                blob_sha256: "a".repeat(64),
                size_bytes: 1,
                source_name: "m.bin".into(),
            }],
            license_name: "MIT".into(),
            context_tokens: None,
            download_size_bytes: 1,
            source_url: None,
        }
    }

    #[test]
    fn translation_model_gate_accepts_only_curated_whisper_small_q5_1() {
        use hewn_runtime::models::ModelSource;
        assert!(ensure_translation_model(
            SpeechTask::Transcribe,
            &fake_model("imported-speech-abc", ModelSource::Imported)
        )
        .is_ok());
        let ok = fake_model("whisper-small-q5_1", ModelSource::Curated);
        assert!(ensure_translation_model(SpeechTask::TranslateToEnglish, &ok).is_ok());
        let err = ensure_translation_model(
            SpeechTask::TranslateToEnglish,
            &fake_model("imported-speech-deadbeef", ModelSource::Imported),
        )
        .unwrap_err();
        assert!(err.contains("whisper-small-q5_1"), "{err}");
        assert!(err.to_lowercase().contains("translate to english"), "{err}");
        // Same id marked imported is still not the curated model.
        let imported_same_id = fake_model("whisper-small-q5_1", ModelSource::Imported);
        assert!(ensure_translation_model(SpeechTask::TranslateToEnglish, &imported_same_id).is_err());
    }

    #[test]
    fn old_transcribe_args_default_to_transcribe_task() {
        let old: TranscribeArgs = serde_json::from_value(serde_json::json!({
            "wavPath": "/tmp/a.wav",
            "language": "auto"
        }))
        .unwrap();
        assert!(old.task.is_none());
        assert_eq!(old.task.unwrap_or_default(), SpeechTask::Transcribe);

        let new: RenderArgs = serde_json::from_value(serde_json::json!({
            "text": "hello",
            "task": "translateToEnglish"
        }))
        .unwrap();
        assert_eq!(new.task, Some(SpeechTask::TranslateToEnglish));
    }

    #[cfg(target_os = "macos")]
    fn temp_handle(name: &str, model_id: &str, source: hewn_runtime::models::ModelSource) -> (HewnHandle, PathBuf) {
        use hewn_runtime::models::InstalledFile;
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "hewn-ffi-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = HewnPaths::new(root.join("data"));
        paths.ensure().unwrap();
        let worker_dir = root.join("worker");
        std::fs::create_dir_all(&worker_dir).unwrap();
        let whisper = worker_dir.join("whisper-cli");
        std::fs::write(&whisper, "#!/bin/sh\nprintf 'Bonjour le monde\\n'\n").unwrap();
        std::fs::set_permissions(&whisper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sha = "a".repeat(64);
        let bytes = b"fake model bytes";
        std::fs::write(paths.blob_path(&sha), bytes).unwrap();
        let model = InstalledModel {
            id: model_id.into(),
            kind: ModelKind::Speech,
            display_name: "Fake".into(),
            model_version: "1".into(),
            source,
            runtime: "whisper-cli".into(),
            prompt_template: None,
            installed_at_unix: 1,
            verified_at_unix: None,
            manifest_sequence: Some(1),
            files: vec![InstalledFile {
                install_name: "m.bin".into(),
                blob_sha256: sha,
                size_bytes: bytes.len() as u64,
                source_name: "m.bin".into(),
            }],
            license_name: "MIT".into(),
            context_tokens: None,
            download_size_bytes: bytes.len() as u64,
            source_url: None,
        };
        let record_path = paths.installed_record_path(model_id).unwrap();
        std::fs::write(&record_path, serde_json::to_string(&model).unwrap()).unwrap();
        let handle = HewnHandle {
            paths,
            worker_dir: Some(worker_dir),
            download_service: DownloadService::approved(),
            download_cancel: Arc::new(AtomicBool::new(false)),
            worker_cancel: Arc::new(AtomicBool::new(false)),
            prepare_cancel: Arc::new(AtomicBool::new(false)),
            speech_helper: WarmSpeechManager::new(HELPER_IDLE_TIMEOUT),
            history_lock: Mutex::new(()),
            history_epoch: AtomicU64::new(0),
            history_revision: AtomicU64::new(0),
            sink: Arc::new(Mutex::new(EventSink { ctx: 0, cb: None })),
        };
        (handle, root)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn speech_renders_hold_unreliable_results_but_typed_previews_do_not() {
        use hewn_runtime::models::ModelSource;
        let (handle, root) = temp_handle("speech-quality", "whisper-small-q5_1", ModelSource::Curated);
        let render = |args: Value| dispatch(&handle, "render", args).expect("render");
        let translating = json!({
            "schemaVersion": 1, "spokenLanguage": "auto", "hiScript": "native", "knScript": "native",
            "resolvedFromApp": null, "spokenLanguageOverridden": false, "hiScriptOverridden": false,
            "knScriptOverridden": false, "outputMode": "translateToEnglish"
        });
        // Fluent but invented English from Kannada speech: only the source language gives it away.
        let translated = render(json!({
            "text": "Thank you very much for watching.", "preferences": translating,
            "spokenLanguage": "kn", "speech": true
        }));
        assert_eq!(translated["status"], "needsReview");
        assert_eq!(translated["automaticInsertAllowed"], false);
        assert_eq!(translated["warnings"][0]["code"], "experimentalLanguage");

        // Text from the local translation model is read first, whatever the language.
        let local = render(json!({
            "text": "The bill is 115 rupees.", "preferences": translating, "spokenLanguage": "hi",
            "speech": true, "modelId": LARGE_SPEECH_MODEL_ID, "textTranslated": true
        }));
        assert_eq!(local["automaticInsertAllowed"], false);
        let small = json!({"text": "ನಮಸ್ಕಾರ", "spokenLanguage": "kn", "speech": true, "modelId": "whisper-small-q5_1"});
        assert_eq!(render(small)["status"], "needsReview");

        let garbled = render(json!({
            "text": ", , , , , ,", "spokenLanguage": "en", "speech": true
        }));
        assert_eq!(garbled["warnings"][0]["code"], "garbledTranscript");

        for clean in [
            json!({"text": "Good morning", "spokenLanguage": "en", "speech": true}),
            json!({"text": "Good morning", "spokenLanguage": "hi", "preferences": translating, "speech": true,
                   "modelId": LARGE_SPEECH_MODEL_ID}),
            json!({"text": "ನಮಸ್ಕಾರ", "spokenLanguage": "kn"}),
            json!({"text": "ನಮಸ್ಕಾರ", "spokenLanguage": "kn", "speech": true, "modelId": LARGE_SPEECH_MODEL_ID}),
        ] {
            assert_eq!(render(clean.clone())["status"], "rendered", "{clean}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn old_ffi_transcribe_request_still_transcribes_and_translation_is_gated() {
        use hewn_runtime::models::ModelSource;
        let (handle, root) = temp_handle("old-transcribe", "whisper-small-q5_1", ModelSource::Curated);
        // Old request with no task field defaults to Transcribe and returns task metadata.
        let legacy = dispatch(
            &handle,
            "transcribe_wav",
            serde_json::json!({"wavPath": "/tmp/does-not-exist.wav", "language": "fr"}),
        )
        .expect("legacy transcribe request works");
        assert_eq!(legacy["text"], "Bonjour le monde");
        assert_eq!(legacy["task"], "transcribe");
        assert_eq!(legacy["modelId"], "whisper-small-q5_1");

        let translated = dispatch(
            &handle,
            "transcribe_wav",
            serde_json::json!({
                "wavPath": "/tmp/does-not-exist.wav",
                "language": "fr",
                "task": "translateToEnglish"
            }),
        )
        .expect("curated model translation request works");
        assert_eq!(translated["task"], "translateToEnglish");
        assert_eq!(translated["text"], "Bonjour le monde");
        drop(handle);
        let _ = std::fs::remove_dir_all(&root);

        let (imported_handle, imported_root) =
            temp_handle("imported-translate", "imported-speech-deadbeef", ModelSource::Imported);
        let old_still_works = dispatch(
            &imported_handle,
            "transcribe_wav",
            serde_json::json!({"wavPath": "/tmp/does-not-exist.wav", "language": "auto"}),
        )
        .expect("imported model still transcribes");
        assert_eq!(old_still_works["task"], "transcribe");
        let rejected = dispatch(
            &imported_handle,
            "transcribe_wav",
            serde_json::json!({
                "wavPath": "/tmp/does-not-exist.wav",
                "language": "auto",
                "task": "translateToEnglish"
            }),
        )
        .unwrap_err();
        assert!(rejected.contains("whisper-small-q5_1"), "{rejected}");
        drop(imported_handle);
        let _ = std::fs::remove_dir_all(&imported_root);
    }

    /// Fake workers that show which model ran: blob "bbb…" is the large speech model.
    #[cfg(target_os = "macos")]
    fn translating_handle(name: &str, extra_models: &[(&str, ModelKind, char)]) -> (HewnHandle, PathBuf) {
        use hewn_runtime::models::ModelSource;
        use std::os::unix::fs::PermissionsExt;
        let (handle, root) = temp_handle(name, "whisper-small-q5_1", ModelSource::Curated);
        let whisper = "#!/bin/sh
case \"$*\" in *'-l auto'*) echo 'auto-detected language: kn (p = 0.9)' >&2 ;; esac
case \"$*\" in
  *' -tr'*) echo 'Whisper English' ;;
  *bbbbbbbb*) echo 'ನಾಳೆ ಸಭೆ ಇದೆ' ;;
  *) echo 'small transcript' ;;
esac
";
        let llama = format!(
            "#!/bin/sh\n[ -e '{}' ] && exit 1\necho 'The meeting is tomorrow.'\n",
            root.join("break-llama").display()
        );
        for (worker, script) in [(WHISPER_BIN, whisper), (LLAMA_BIN, llama.as_str())] {
            let path = root.join("worker").join(worker);
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for (id, kind, digit) in extra_models {
            let sha = digit.to_string().repeat(64);
            std::fs::write(handle.paths.blob_path(&sha), b"x").unwrap();
            let mut model = fake_model(id, ModelSource::Curated);
            model.kind = *kind;
            model.files[0].blob_sha256 = sha;
            let record = handle.paths.installed_record_path(id).unwrap();
            std::fs::write(record, serde_json::to_string(&model).unwrap()).unwrap();
        }
        (handle, root)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn hard_languages_use_the_large_model_and_then_the_translation_model() {
        const TRANSLATOR: (&str, ModelKind, char) = (hewn_runtime::models::TRANSLATION_MODEL_ID, ModelKind::Translate, 'c');
        const LARGE: (&str, ModelKind, char) = (LARGE_SPEECH_MODEL_ID, ModelKind::Speech, 'b');
        let dictate = |handle: &HewnHandle, language: &str, task: &str| {
            dispatch(handle, "transcribe_wav", json!({"wavPath": "/tmp/none.wav", "language": language, "task": task}))
                .expect("dictation")
        };
        let (handle, root) = translating_handle("local-translation", &[LARGE, TRANSLATOR]);
        for language in ["kn", "auto"] {
            let english = dictate(&handle, language, "translateToEnglish");
            assert_eq!(english["text"], "The meeting is tomorrow.", "{language}");
            assert_eq!(english["sourceText"], "ನಾಳೆ ಸಭೆ ಇದೆ");
            assert_eq!(english["task"], "translateToEnglish");
            assert_eq!(english["modelId"], LARGE_SPEECH_MODEL_ID);
            let native = dictate(&handle, language, "transcribe");
            assert_eq!(native["text"], "ನಾಳೆ ಸಭೆ ಇದೆ", "{language}");
            assert_eq!(native["modelId"], LARGE_SPEECH_MODEL_ID);
            assert!(native.get("sourceText").is_none());
        }
        // Languages Whisper translates well keep its direct English.
        assert_eq!(dictate(&handle, "fr", "translateToEnglish")["text"], "Whisper English");
        assert_eq!(dictate(&handle, "hi", "translateToEnglish")["text"], "Whisper English");
        assert_eq!(dictate(&handle, "fr", "transcribe")["modelId"], "whisper-small-q5_1");

        let drafted = json!({"text": "ನಾಳೆ ಸಭೆ ಇದೆ", "source": "kn", "target": "en"});
        assert_eq!(dispatch(&handle, "translate_text", drafted).unwrap()["text"], "The meeting is tomorrow.");
        // English letters are not a Hindi translation.
        let wrong_script = json!({"text": "ನಾಳೆ ಸಭೆ ಇದೆ", "source": "kn", "target": "hi"});
        assert!(dispatch(&handle, "translate_text", wrong_script).unwrap_err().contains("Hindi"));

        // A failed translation keeps the words, and says that they are not English.
        std::fs::write(root.join("break-llama"), b"").unwrap();
        let kept = dictate(&handle, "kn", "translateToEnglish");
        assert_eq!(kept["text"], "ನಾಳೆ ಸಭೆ ಇದೆ");
        assert_eq!(kept["task"], "transcribe");
        assert!(kept["translationError"].is_string());
        let _ = std::fs::remove_dir_all(&root);

        // One model alone: a translator needs a transcript it can trust.
        let (handle, root) = translating_handle("no-translator", &[LARGE]);
        assert_eq!(dictate(&handle, "kn", "translateToEnglish")["text"], "Whisper English");
        assert!(dispatch(&handle, "translate_text", json!({"text": "a", "source": "kn", "target": "en"})).is_err());
        let _ = std::fs::remove_dir_all(&root);
        let (handle, root) = translating_handle("no-large", &[TRANSLATOR]);
        assert_eq!(dictate(&handle, "kn", "translateToEnglish")["text"], "Whisper English");
        assert_eq!(dictate(&handle, "ta", "translateToEnglish")["text"], "Whisper English");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ffi_render_translation_and_mode_mismatch_paths() {
        let (handle, root) = temp_handle("render-mode", "whisper-small-q5_1", hewn_runtime::models::ModelSource::Curated);
        // Explicit resolved preferences with translate mode and task returns identity mapping,
        // even when the source hint/detected language is Hindi.
        let prefs = resolved(OutputMode::TranslateToEnglish);
        let data = dispatch(
            &handle,
            "render",
            serde_json::json!({
                "text": "Hello world",
                "spokenLanguage": "hi",
                "detectedLanguage": "hi",
                "preferences": prefs,
                "task": "translateToEnglish"
            }),
        )
        .unwrap();
        assert_eq!(data["original"], "Hello world");
        assert_eq!(data["rendered"], "Hello world");
        assert_eq!(data["status"], "rendered");
        assert_eq!(data["warnings"].as_array().map(Vec::len), Some(0));

        let mismatch = dispatch(
            &handle,
            "render",
            serde_json::json!({
                "text": "Hello world",
                "preferences": resolved(OutputMode::Hinglish),
                "task": "translateToEnglish"
            }),
        )
        .unwrap_err();
        assert!(mismatch.to_lowercase().contains("mismatch") || mismatch.contains("requires"), "{mismatch}");

        let mismatch2 = dispatch(
            &handle,
            "render",
            serde_json::json!({
                "text": "Hello world",
                "preferences": resolved(OutputMode::TranslateToEnglish),
                "task": "transcribe"
            }),
        )
        .unwrap_err();
        assert!(mismatch2.contains("translateToEnglish"), "{mismatch2}");

        // Old argument path (no preferences/task) keeps working against stored legacy prefs.
        let old = dispatch(
            &handle,
            "render",
            serde_json::json!({"text": "déjà, ça", "hiScript": "romanized", "knScript": "native"}),
        )
        .unwrap();
        assert_eq!(old["rendered"], "déjà, ça");
        assert_eq!(old["status"], "rendered");
        drop(handle);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn history_test_handle(name: &str) -> (HewnHandle, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "hewn-ffi-history-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let paths = HewnPaths::new(&root);
        let _ = paths.ensure();
        let handle = HewnHandle {
            paths,
            worker_dir: None,
            download_service: DownloadService::approved(),
            download_cancel: Arc::new(AtomicBool::new(false)),
            worker_cancel: Arc::new(AtomicBool::new(false)),
            prepare_cancel: Arc::new(AtomicBool::new(false)),
            speech_helper: WarmSpeechManager::new(HELPER_IDLE_TIMEOUT),
            history_lock: Mutex::new(()),
            history_epoch: AtomicU64::new(0),
            history_revision: AtomicU64::new(0),
            sink: Arc::new(Mutex::new(EventSink { ctx: 0, cb: None })),
        };
        (handle, root)
    }

    fn enable_history(handle: &HewnHandle) -> serde_json::Value {
        let mut settings = AppSettings::default();
        settings.save_history = true;
        dispatch(
            handle,
            "save_app_settings",
            serde_json::to_value(settings).unwrap(),
        )
        .unwrap()
    }

    fn disable_history(handle: &HewnHandle) -> Result<serde_json::Value, String> {
        let mut settings = load_app_settings(&handle.paths).unwrap();
        settings.save_history = false;
        dispatch(
            handle,
            "save_app_settings",
            serde_json::to_value(settings).unwrap(),
        )
    }

    #[test]
    fn ffi_history_epoch_drops_stale_queued_appends_after_clear_and_disable() {
        let (handle, root) = history_test_handle("epoch");
        let saved = enable_history(&handle);
        assert_eq!(saved["historyRetention"], "sevenDays");
        let epoch1 = dispatch(&handle, "history_epoch", json!({})).unwrap()["epoch"]
            .as_u64()
            .unwrap();

        let appended = dispatch(
            &handle,
            "append_history",
            json!({"text": "first", "appName": "Notes", "epoch": epoch1}),
        )
        .unwrap();
        assert_eq!(appended.as_array().unwrap().len(), 1);
        let state_before = dispatch(&handle, "history_state", json!({})).unwrap();
        let rev_before_clear = state_before["revision"].as_u64().unwrap();
        assert_eq!(state_before["entries"][0]["text"], "first");

        dispatch(&handle, "clear_history", json!({})).unwrap();
        let epoch2 = dispatch(&handle, "history_epoch", json!({})).unwrap()["epoch"]
            .as_u64()
            .unwrap();
        assert!(epoch2 > epoch1);
        let state_after_clear = dispatch(&handle, "history_state", json!({})).unwrap();
        assert!(state_after_clear["revision"].as_u64().unwrap() > rev_before_clear);
        assert!(state_after_clear["entries"].as_array().unwrap().is_empty());

        // A queued append carrying the pre-clear epoch must not resurrect history.
        let stale = dispatch(
            &handle,
            "append_history",
            json!({"text": "ghost", "appName": "Notes", "epoch": epoch1}),
        )
        .unwrap();
        assert!(stale.as_array().unwrap().is_empty());
        assert!(dispatch(&handle, "list_history", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty());

        let fresh = dispatch(
            &handle,
            "append_history",
            json!({"text": "second", "appName": "Notes", "epoch": epoch2}),
        )
        .unwrap();
        assert_eq!(fresh.as_array().unwrap().len(), 1);
        assert_eq!(fresh[0]["text"], "second");
        let state = dispatch(&handle, "history_state", json!({})).unwrap();
        assert_eq!(state["entries"].as_array().unwrap().len(), 1);
        assert_eq!(state["entries"][0]["text"], "second");

        let saved_off = disable_history(&handle).unwrap();
        assert_eq!(saved_off["saveHistory"], false);
        let epoch3 = dispatch(&handle, "history_epoch", json!({})).unwrap()["epoch"]
            .as_u64()
            .unwrap();
        assert!(epoch3 > epoch2);
        assert!(!handle.paths.history_file().exists(), "disabling deletes history file");
        let after_disable = dispatch(
            &handle,
            "append_history",
            json!({"text": "must not return", "appName": "Notes", "epoch": epoch2}),
        )
        .unwrap();
        assert!(after_disable.as_array().unwrap().is_empty());
        assert!(dispatch(&handle, "list_history", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty());
        drop(handle);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ffi_history_delete_entry_and_state_revision() {
        use hewn_runtime::store::HistoryEntry;
        let (handle, root) = history_test_handle("delete");
        enable_history(&handle);
        let epoch = dispatch(&handle, "history_epoch", json!({})).unwrap()["epoch"]
            .as_u64()
            .unwrap();
        dispatch(
            &handle,
            "append_history",
            json!({"text": "keep one", "appName": "Notes", "epoch": epoch}),
        )
        .unwrap();
        dispatch(
            &handle,
            "append_history",
            json!({"text": "delete me", "appName": "Mail", "epoch": epoch}),
        )
        .unwrap();
        let state = dispatch(&handle, "history_state", json!({})).unwrap();
        let entries: Vec<HistoryEntry> =
            serde_json::from_value(state["entries"].clone()).unwrap();
        assert_eq!(entries.len(), 2);
        let target = entries
            .iter()
            .find(|e| e.text == "delete me")
            .unwrap()
            .id
            .clone();
        let rev_before = state["revision"].as_u64().unwrap();
        let remaining = dispatch(
            &handle,
            "delete_history_entry",
            json!({"id": target}),
        )
        .unwrap();
        assert_eq!(remaining.as_array().unwrap().len(), 1);
        assert_eq!(remaining[0]["text"], "keep one");
        let after = dispatch(&handle, "history_state", json!({})).unwrap();
        assert!(after["revision"].as_u64().unwrap() > rev_before);
        assert_eq!(after["entries"].as_array().unwrap().len(), 1);
        drop(handle);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ffi_history_concurrent_appends_are_serialized() {
        let (handle, root) = history_test_handle("concurrent");
        enable_history(&handle);
        let epoch = dispatch(&handle, "history_epoch", json!({})).unwrap()["epoch"]
            .as_u64()
            .unwrap();
        std::thread::scope(|scope| {
            let mut joins = Vec::new();
            for i in 0..8u32 {
                let handle_ref = &handle;
                joins.push(scope.spawn(move || {
                    dispatch(
                        handle_ref,
                        "append_history",
                        json!({
                            "text": format!("entry {i}"),
                            "appName": "Notes",
                            "epoch": epoch,
                        }),
                    )
                    .unwrap()
                }));
            }
            for join in joins {
                let result = join.join().unwrap();
                assert!(!result.as_array().unwrap().is_empty());
            }
        });
        let state = dispatch(&handle, "history_state", json!({})).unwrap();
        let entries = state["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 8, "no concurrent append may be lost: {entries:?}");
        let mut texts: Vec<String> = entries
            .iter()
            .map(|e| e["text"].as_str().unwrap().to_string())
            .collect();
        texts.sort();
        let mut expected: Vec<String> = (0..8).map(|i| format!("entry {i}")).collect();
        expected.sort();
        assert_eq!(texts, expected);
        drop(handle);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ffi_history_retention_change_prunes_without_resurrecting_old_entries() {
        use hewn_runtime::store::{save_history, HistoryEntry};
        let (handle, root) = history_test_handle("retention");
        let mut settings = AppSettings::default();
        settings.save_history = true;
        settings.history_retention = Some(hewn_core::prefs::HistoryRetention::KeepAll);
        dispatch(
            &handle,
            "save_app_settings",
            serde_json::to_value(settings.clone()).unwrap(),
        )
        .unwrap();
        let epoch = dispatch(&handle, "history_epoch", json!({})).unwrap()["epoch"]
            .as_u64()
            .unwrap();
        let now = now_unix();
        save_history(
            &handle.paths,
            vec![HistoryEntry {
                id: "old-entry".into(),
                created_at_unix: now.saturating_sub(8 * 24 * 60 * 60),
                app_name: None,
                text: "stale old".into(),
            }],
        )
        .unwrap();
        let rev_before = dispatch(&handle, "history_state", json!({})).unwrap()["revision"]
            .as_u64()
            .unwrap();
        settings.history_retention = Some(hewn_core::prefs::HistoryRetention::SevenDays);
        dispatch(
            &handle,
            "save_app_settings",
            serde_json::to_value(settings).unwrap(),
        )
        .unwrap();
        let state = dispatch(&handle, "history_state", json!({})).unwrap();
        assert!(state["entries"].as_array().unwrap().is_empty());
        assert!(state["revision"].as_u64().unwrap() >= rev_before);

        // A queued append from before the retention change may still complete, but it can
        // only add its new entry; pruned old entries never come back.
        let appended = dispatch(
            &handle,
            "append_history",
            json!({"text": "new entry", "appName": "Notes", "epoch": epoch}),
        )
        .unwrap();
        assert_eq!(appended.as_array().unwrap().len(), 1);
        assert_eq!(appended[0]["text"], "new entry");
        assert!(appended
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["text"] != "stale old"));
        drop(handle);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn ffi_history_disable_delete_error_is_reported_and_settings_roll_back() {
        let (handle, root) = history_test_handle("disable-error");
        enable_history(&handle);
        let epoch = dispatch(&handle, "history_epoch", json!({})).unwrap()["epoch"]
            .as_u64()
            .unwrap();
        dispatch(
            &handle,
            "append_history",
            json!({"text": "keep safe", "appName": "Notes", "epoch": epoch}),
        )
        .unwrap();
        let history_path = handle.paths.history_file();
        std::fs::remove_file(&history_path).unwrap();
        std::fs::create_dir(&history_path).unwrap();
        let err = disable_history(&handle).unwrap_err();
        assert!(
            err.contains("delete local history") || err.contains("disabling"),
            "unexpected error: {err}"
        );
        let settings = load_app_settings(&handle.paths).unwrap();
        assert!(
            settings.save_history,
            "failed disable must roll settings back to enabled"
        );
        assert!(history_path.is_dir());
        drop(handle);
        let _ = std::fs::remove_dir_all(&root);
    }
}
