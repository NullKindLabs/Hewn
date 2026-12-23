//! C ABI bridge exposing `hewn-core` and `hewn-runtime` to native macOS SwiftUI.
//!
//! All calls pass UTF-8 JSON and return `{"ok":true,"data":...}` or `{"ok":false,"error":"..."}`.
//! Every extern entrypoint catches panics so unwinding never crosses the FFI boundary.

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hewn_core::diff::{assemble_rewrite, validate_rewrite, RewriteReview};
use hewn_core::glossary::Glossary;
use hewn_core::insertion::{
    confirmed_paste_clipboard_flags, expected_text_after_paste, unconfirmed_paste_clipboard_flags,
};
use hewn_core::lang::{ScriptPreference, SpokenLanguage};
use hewn_core::packs::{ModelKind, VerifiedCatalog};
use hewn_core::prefs::{
    resolve_preferences, AppOverride, AppSettings, GlobalPreferences, ResolvedPreferences,
};
use hewn_core::render::{
    render_transcript, PackVersions, RecognitionMetadata, RenderInput,
};
use hewn_core::rewrite::{build_rewrite_prompt, PromptTemplate, REWRITE_DEADLINE_MS};
use hewn_runtime::catalog::embedded_catalog;
use hewn_runtime::download::{fetch_catalog_model, DownloadProgress, DownloadService};
use hewn_runtime::models::{
    active_model_for, check_entry_compatibility, import_rewrite_model, import_speech_model,
    list_installed, remove_model, rollback_model, verify_model,
};
use hewn_runtime::paths::HewnPaths;
use hewn_runtime::store::{
    delete_history, load_app_settings, load_glossary, load_history, load_overrides,
    load_preferences, now_unix, reset_app_override, save_app_settings, save_glossary,
    save_history, save_preferences, set_app_override, HistoryEntry,
};
use hewn_runtime::temp::cleanup_stale_files;
use hewn_runtime::workers::{
    rewrite_with_llama, transcribe_wav, WorkerStatus, LLAMA_BIN, LLAMA_FALLBACK_BIN, WHISPER_BIN,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const TRANSCRIBE_TIMEOUT_SECS: u64 = 120;
const MAX_HISTORY_ENTRIES: usize = 200;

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
    sink: Arc<Mutex<EventSink>>,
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

fn dispatch(handle: &HewnHandle, method: &str, args: Value) -> Result<Value, String> {
    match method {
        "bootstrap" => {
            let _ = handle.paths.ensure();
            let _ = cleanup_stale_files(&handle.paths.tmp_dir());
            let prefs = load_preferences(&handle.paths).unwrap_or_default();
            let overrides = load_overrides(&handle.paths).unwrap_or_default();
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            let glossary = load_glossary(&handle.paths).unwrap_or_default();
            let history = load_history(&handle.paths, settings.save_history).unwrap_or_default();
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
            let settings: AppSettings = serde_json::from_value(args).map_err(|e| e.to_string())?;
            save_app_settings(&handle.paths, &settings).map_err(|e| e.to_string())?;
            if !settings.save_history {
                let _ = delete_history(&handle.paths);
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

        "list_history" => {
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            let entries = load_history(&handle.paths, settings.save_history).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(entries).map_err(|e| e.to_string())?)
        }

        "append_history" => {
            let settings = load_app_settings(&handle.paths).unwrap_or_default();
            if !settings.save_history {
                return Ok(json!([]));
            }
            let text = args.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if text.is_empty() {
                let entries = load_history(&handle.paths, true).unwrap_or_default();
                return Ok(serde_json::to_value(entries).map_err(|e| e.to_string())?);
            }
            let app_name = args.get("appName").and_then(Value::as_str).map(|s| s.to_string());
            let mut entries = load_history(&handle.paths, true).unwrap_or_default();
            let id = format!("h-{}-{}", now_unix(), entries.len());
            entries.insert(
                0,
                HistoryEntry {
                    id,
                    created_at_unix: now_unix(),
                    app_name,
                    text,
                },
            );
            entries.truncate(MAX_HISTORY_ENTRIES);
            save_history(&handle.paths, entries.clone()).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(entries).map_err(|e| e.to_string())?)
        }

        "clear_history" => {
            delete_history(&handle.paths).map_err(|e| e.to_string())?;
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
            #[derive(Deserialize)]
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
                model_id: Option<String>,
            }
            let req: RenderArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let global = load_preferences(&handle.paths).unwrap_or_default();
            let overrides = load_overrides(&handle.paths).unwrap_or_default();
            let mut prefs = resolve_preferences(&global, &overrides, req.app_id.as_deref());
            if let Some(lang) = req.spoken_language {
                prefs.spoken_language = lang;
            }
            if let Some(hi) = req.hi_script {
                prefs.hi_script = hi;
            }
            if let Some(kn) = req.kn_script {
                prefs.kn_script = kn;
            }
            let glossary = load_glossary(&handle.paths).unwrap_or_default();
            let terms: Vec<String> = glossary.entries.into_iter().map(|e| e.term).collect();
            let mut input = RenderInput::new(req.text, prefs);
            input.glossary_terms = terms;
            input.pack_versions = PackVersions::default();
            input.metadata = RecognitionMetadata {
                detected_language: req.detected_language,
                engine_hint: req.spoken_language,
                ..RecognitionMetadata::default()
            };
            let result = render_transcript(&input);
            Ok(serde_json::to_value(result).map_err(|e| e.to_string())?)
        }

        "transcribe_wav" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct TranscribeArgs {
                wav_path: String,
                language: SpokenLanguage,
            }
            let req: TranscribeArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
            let whisper_cli = handle
                .find_worker(WHISPER_BIN)
                .ok_or_else(|| "Bundled whisper-cli worker is missing".to_string())?;
            let model = active_model_for(&handle.paths, ModelKind::Speech)
                .ok_or_else(|| "No local speech model is installed. Download or import one in Local models.".to_string())?;
            let model_path = model.primary_path(&handle.paths).map_err(|e| e.to_string())?;

            handle.worker_cancel.store(false, Ordering::SeqCst);
            let output = transcribe_wav(
                &whisper_cli,
                &model_path,
                Path::new(&req.wav_path),
                req.language,
                Duration::from_secs(TRANSCRIBE_TIMEOUT_SECS),
                &handle.worker_cancel,
            )
            .map_err(|e| e.to_string())?;

            Ok(json!({
                "text": output.text,
                "detectedLanguage": output.detected_language,
                "elapsedMs": output.elapsed_ms,
                "modelId": model.id,
            }))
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
            Ok(json!({
                "rolledBack": rolled,
                "installedModels": list_installed(&handle.paths),
            }))
        }

        "remove_model" => {
            let model_id = args.get("modelId").and_then(Value::as_str).ok_or("missing modelId")?;
            remove_model(&handle.paths, model_id).map_err(|e| e.to_string())?;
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
