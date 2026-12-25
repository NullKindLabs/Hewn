//! Local model store: content-addressed blobs, installed/previous records, atomic installs,
//! rollback, verified removal and validated user imports. Curated and user-supplied models are
//! kept separate by `source`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hewn_core::packs::{file_sha256_hex, ModelEntry, ModelFile, ModelKind};
use hewn_core::rewrite::PromptTemplate;
use hewn_core::SpokenLanguage;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::gguf::{inspect_gguf, validate_whisper_bin};
use crate::paths::{safe_model_id, HewnPaths};
use crate::store::{atomic_write, now_unix};
use crate::temp::{unique_temp_path, TempGuard};
use crate::workers::SpeechTask;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelSource {
    Curated,
    Imported,
}

impl ModelSource {
    pub fn label(self) -> &'static str {
        match self {
            ModelSource::Curated => "Curated catalog",
            ModelSource::Imported => "User-supplied import",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledFile {
    pub install_name: String,
    pub blob_sha256: String,
    pub size_bytes: u64,
    pub source_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledModel {
    pub id: String,
    pub kind: ModelKind,
    pub display_name: String,
    pub model_version: String,
    pub source: ModelSource,
    pub runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_template: Option<String>,
    pub installed_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_sequence: Option<u64>,
    pub files: Vec<InstalledFile>,
    pub license_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u32>,
    pub download_size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ModelError {
    #[error("local file error: {0}")]
    Io(String),
    #[error("model is not installed: {0}")]
    NotFound(String),
    #[error("installed model record is invalid: {0}")]
    InvalidRecord(String),
    #[error("downloaded or installed file {file} has the wrong SHA-256 (expected {expected}, got {actual})")]
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },
    #[error("file {file} has the wrong size (expected {expected} bytes, got {actual})")]
    SizeMismatch {
        file: String,
        expected: u64,
        actual: u64,
    },
    #[error("model file is missing from local storage: {0}")]
    MissingBlob(String),
    #[error("model file is invalid: {0}")]
    InvalidFile(String),
    #[error("model is not compatible with this build: {0}")]
    Incompatible(String),
    #[error("no previous working version is available for {0}")]
    NoPreviousVersion(String),
    #[error("model download failed: {0}")]
    Download(String),
    #[error("model download was cancelled")]
    Cancelled,
    #[error("model download timed out")]
    Timeout,
    #[error("model is not supported for this action: {0}")]
    Unsupported(String),
}

fn io_err(e: std::io::Error) -> ModelError {
    ModelError::Io(e.to_string())
}

/// Exclusive OS file lock serializing model-store transactions across processes and threads
/// (downloads/.part publishing, imports, record installs, verification, rollback, removal and
/// garbage collection). The lock is released when the guard (and its file handle) drops.
pub(crate) struct ModelStoreLock {
    _file: std::fs::File,
}

fn open_model_store_lock(paths: &HewnPaths) -> Result<std::fs::File, ModelError> {
    paths.ensure().map_err(io_err)?;
    let lock_path = paths.model_store_lock_path();
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(&lock_path).map_err(|e| {
        ModelError::Io(format!("cannot open model store lock {}: {e}", lock_path.display()))
    })
}

pub(crate) fn lock_model_store(paths: &HewnPaths) -> Result<ModelStoreLock, ModelError> {
    let lock_path = paths.model_store_lock_path();
    let file = open_model_store_lock(paths)?;
    file.lock().map_err(|e| {
        ModelError::Io(format!("cannot lock model store {}: {e}", lock_path.display()))
    })?;
    Ok(ModelStoreLock { _file: file })
}

/// Cancelable variant for downloads. Polls the non-blocking OS lock with a short sleep so a
/// queued download whose cancel flag is set returns `ModelError::Cancelled` promptly instead of
/// waiting for another process to finish a long download/transaction.
pub(crate) fn lock_model_store_cancelable(
    paths: &HewnPaths,
    cancel: &AtomicBool,
) -> Result<ModelStoreLock, ModelError> {
    let lock_path = paths.model_store_lock_path();
    let file = open_model_store_lock(paths)?;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(ModelError::Cancelled);
        }
        match file.try_lock() {
            Ok(()) => {
                // If cancellation raced with acquiring the lock, drop it without doing work.
                if cancel.load(Ordering::SeqCst) {
                    return Err(ModelError::Cancelled);
                }
                return Ok(ModelStoreLock { _file: file });
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(ModelError::Io(format!(
                    "cannot lock model store {}: {e}",
                    lock_path.display()
                )));
            }
        }
    }
}

impl InstalledModel {
    /// Primary weight file. Afterquill's curated models and tested imports are single-file models.
    pub fn primary_path(&self, paths: &HewnPaths) -> Result<PathBuf, ModelError> {
        let first = self
            .files
            .first()
            .ok_or_else(|| ModelError::InvalidRecord(format!("model {} has no files", self.id)))?;
        let path = paths.blob_path(&first.blob_sha256);
        if !path.is_file() {
            return Err(ModelError::MissingBlob(first.blob_sha256.clone()));
        }
        Ok(path)
    }

    pub fn prompt_template(&self) -> Option<PromptTemplate> {
        self.prompt_template
            .as_deref()
            .and_then(PromptTemplate::parse)
    }

    pub fn total_size_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size_bytes).sum()
    }
}

pub fn list_installed(paths: &HewnPaths) -> Vec<InstalledModel> {
    let mut models = Vec::new();
    let Ok(entries) = std::fs::read_dir(paths.installed_dir()) else {
        return models;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(model) = serde_json::from_str::<InstalledModel>(&raw) {
                models.push(model);
            }
        }
    }
    models.sort_by(|a, b| a.display_name.cmp(&b.display_name).then(a.id.cmp(&b.id)));
    models
}

/// Curated multilingual speech model that is approved for the opt-in, one-pass English-only
/// translation task. Imported or other speech models stay transcription-only.
pub const ENGLISH_TRANSLATION_MODEL_ID: &str = "whisper-small-q5_1";

pub fn supports_english_translation(model: &InstalledModel) -> bool {
    model.kind == ModelKind::Speech
        && matches!(model.id.as_str(), ENGLISH_TRANSLATION_MODEL_ID | LARGE_SPEECH_MODEL_ID)
        && model.source == ModelSource::Curated
}

/// Optional curated model that translates text between the supported languages.
pub const TRANSLATION_MODEL_ID: &str = "gemma-4-e2b-it-q4_0";

/// Optional curated model for languages the default one mishears.
pub const LARGE_SPEECH_MODEL_ID: &str = "whisper-large-v3-q5_0";

pub fn is_large_speech_model(model: &InstalledModel) -> bool {
    model.id == LARGE_SPEECH_MODEL_ID && model.source == ModelSource::Curated
}

/// Speech model for one dictation: the large one, when installed, for languages that need it and
/// for English translation that the active model cannot do; otherwise the normal active model.
pub fn speech_model_for(paths: &HewnPaths, language: SpokenLanguage, task: SpeechTask) -> Option<InstalledModel> {
    let mut models = list_installed(paths);
    // A damaged large model must not stop dictation that the standard one can do.
    models.retain(|m| !is_large_speech_model(m) || model_files_present(paths, m));
    select_speech_model(&models, language, task)
}

/// The model to use when the large one fails.
pub fn standard_speech_model(paths: &HewnPaths) -> Option<InstalledModel> {
    active_model_for(paths, ModelKind::Speech).filter(|m| !is_large_speech_model(m) && model_files_present(paths, m))
}

/// Whether every file of an installed model is on disk with the right size.
pub fn model_files_present(paths: &HewnPaths, model: &InstalledModel) -> bool {
    !model.files.is_empty()
        && model.files.iter().all(|f| {
            std::fs::metadata(paths.blob_path(&f.blob_sha256)).is_ok_and(|m| m.len() == f.size_bytes)
        })
}

fn select_speech_model(models: &[InstalledModel], language: SpokenLanguage, task: SpeechTask) -> Option<InstalledModel> {
    let active = select_active_model(models, ModelKind::Speech);
    let cannot_translate =
        task == SpeechTask::TranslateToEnglish && !active.as_ref().is_some_and(supports_english_translation);
    if language.prefers_large_speech_model() || cannot_translate {
        if let Some(large) = models.iter().find(|m| is_large_speech_model(m)) {
            return Some(large.clone());
        }
    }
    active
}

/// Select the active model for a kind without letting user imports silently replace the
/// curated default. Curated installs always take precedence (preferring Afterquill's defaults, then
/// the newest catalog sequence). The large speech model is an addition for some languages, so it
/// becomes active only when there is no other speech model. If only user imports exist, the earliest-installed import stays
/// active so importing another file does not change which model dictation uses.
pub fn select_active_model(models: &[InstalledModel], kind: ModelKind) -> Option<InstalledModel> {
    let mut curated: Vec<&InstalledModel> = models
        .iter()
        .filter(|m| m.kind == kind && m.source == ModelSource::Curated)
        .collect();
    if models.iter().any(|m| m.kind == kind && !is_large_speech_model(m)) {
        curated.retain(|m| !is_large_speech_model(m));
    }
    let preferred_id = match kind {
        ModelKind::Speech => "whisper-small-q5_1",
        ModelKind::Rewrite => "smollm2-360m-instruct-q4km",
        ModelKind::Translate => TRANSLATION_MODEL_ID,
    };
    curated.sort_by(|a, b| {
        let a_default = a.id == preferred_id;
        let b_default = b.id == preferred_id;
        b_default
            .cmp(&a_default)
            .then(b.manifest_sequence.cmp(&a.manifest_sequence))
            .then(a.id.cmp(&b.id))
    });
    if let Some(first) = curated.first() {
        return Some((*first).clone());
    }
    let mut imported: Vec<&InstalledModel> = models
        .iter()
        .filter(|m| m.kind == kind && m.source == ModelSource::Imported)
        .collect();
    imported.sort_by(|a, b| a.installed_at_unix.cmp(&b.installed_at_unix).then(a.id.cmp(&b.id)));
    imported.first().map(|m| (*m).clone())
}

/// Active installed model for a kind from the local store.
pub fn active_model_for(paths: &HewnPaths, kind: ModelKind) -> Option<InstalledModel> {
    select_active_model(&list_installed(paths), kind)
}

pub fn load_installed(paths: &HewnPaths, model_id: &str) -> Result<InstalledModel, ModelError> {
    let path = paths.installed_record_path(model_id).map_err(ModelError::InvalidRecord)?;
    let raw = std::fs::read_to_string(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ModelError::NotFound(model_id.to_string())
        } else {
            io_err(e)
        }
    })?;
    serde_json::from_str(&raw).map_err(|e| ModelError::InvalidRecord(e.to_string()))
}

pub fn load_previous(paths: &HewnPaths, model_id: &str) -> Option<InstalledModel> {
    let path = paths.previous_record_path(model_id).ok()?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn verify_record_files(paths: &HewnPaths, record: &InstalledModel) -> Result<(), ModelError> {
    if record.files.is_empty() {
        return Err(ModelError::InvalidRecord("record has no files".into()));
    }
    for f in &record.files {
        let blob = paths.blob_path(&f.blob_sha256);
        let meta = std::fs::metadata(&blob).map_err(|_| ModelError::MissingBlob(f.blob_sha256.clone()))?;
        if meta.len() != f.size_bytes {
            return Err(ModelError::SizeMismatch {
                file: f.install_name.clone(),
                expected: f.size_bytes,
                actual: meta.len(),
            });
        }
        let actual = file_sha256_hex(&blob).map_err(io_err)?;
        if actual != f.blob_sha256 {
            return Err(ModelError::ChecksumMismatch {
                file: f.install_name.clone(),
                expected: f.blob_sha256.clone(),
                actual,
            });
        }
    }
    Ok(())
}

/// Verify all blob hashes/sizes for an installed model and stamp `verifiedAt`.
pub fn verify_model(paths: &HewnPaths, model_id: &str) -> Result<InstalledModel, ModelError> {
    let _lock = lock_model_store(paths)?;
    verify_model_locked(paths, model_id)
}

fn verify_model_locked(paths: &HewnPaths, model_id: &str) -> Result<InstalledModel, ModelError> {
    let mut record = load_installed(paths, model_id)?;
    verify_record_files(paths, &record)?;
    record.verified_at_unix = Some(now_unix());
    save_record_atomic(paths, &record)?;
    Ok(record)
}

fn save_record_atomic(paths: &HewnPaths, record: &InstalledModel) -> Result<(), ModelError> {
    let path = paths
        .installed_record_path(&record.id)
        .map_err(ModelError::InvalidRecord)?;
    let json = serde_json::to_string_pretty(record).map_err(|e| ModelError::InvalidRecord(e.to_string()))?;
    atomic_write(&path, json.as_bytes()).map_err(io_err)
}

/// Install a new record atomically. If a working version is already installed it is demoted to
/// `previous/` first, so a failed verification leaves the last working version intact.
pub fn record_installed(paths: &HewnPaths, record: InstalledModel) -> Result<InstalledModel, ModelError> {
    let _lock = lock_model_store(paths)?;
    record_installed_locked(paths, record)
}

/// Caller must already hold the model-store lock.
pub(crate) fn record_installed_locked(
    paths: &HewnPaths,
    record: InstalledModel,
) -> Result<InstalledModel, ModelError> {
    paths.ensure().map_err(io_err)?;
    safe_model_id(&record.id).map_err(ModelError::InvalidRecord)?;
    let installed_path = paths
        .installed_record_path(&record.id)
        .map_err(ModelError::InvalidRecord)?;
    let previous_path = paths
        .previous_record_path(&record.id)
        .map_err(ModelError::InvalidRecord)?;
    let previous_bytes = std::fs::read(&installed_path).ok();
    // Demote the current version only if its files still verify (retain last *working* version).
    if let Some(bytes) = &previous_bytes {
        if let Ok(old) = serde_json::from_slice::<InstalledModel>(bytes) {
            if verify_record_files(paths, &old).is_ok() {
                atomic_write(&previous_path, bytes).map_err(io_err)?;
            }
        }
    }
    let json = serde_json::to_string_pretty(&record).map_err(|e| ModelError::InvalidRecord(e.to_string()))?;
    atomic_write(&installed_path, json.as_bytes()).map_err(io_err)?;
    if let Err(err) = verify_record_files(paths, &record) {
        // Restore whatever was installed before this attempt.
        match previous_bytes {
            Some(bytes) => {
                let _ = atomic_write(&installed_path, &bytes);
            }
            None => {
                let _ = std::fs::remove_file(&installed_path);
            }
        }
        return Err(err);
    }
    Ok(record)
}

/// Build an installed record for a curated catalog entry from already-downloaded blobs.
/// `blob_shas` maps each catalog file (by index) to its verified blob SHA-256.
pub fn build_curated_record(
    entry: &ModelEntry,
    blob_shas: &[String],
    sequence: u64,
) -> Result<InstalledModel, ModelError> {
    if blob_shas.len() != entry.files.len() {
        return Err(ModelError::InvalidRecord("blob list does not match model files".into()));
    }
    let files = entry
        .files
        .iter()
        .zip(blob_shas.iter())
        .map(|(f, sha)| InstalledFile {
            install_name: f.install_name.clone(),
            blob_sha256: sha.clone(),
            size_bytes: f.size_bytes,
            source_name: f.name.clone(),
        })
        .collect();
    Ok(InstalledModel {
        id: entry.id.clone(),
        kind: entry.kind,
        display_name: entry.display_name.clone(),
        model_version: entry.model_version.clone(),
        source: ModelSource::Curated,
        runtime: entry.runtime.clone(),
        prompt_template: entry.prompt_template.clone(),
        installed_at_unix: now_unix(),
        verified_at_unix: None,
        manifest_sequence: Some(sequence),
        files,
        license_name: entry.license.name.clone(),
        context_tokens: entry.context_tokens,
        download_size_bytes: entry.download_size_bytes,
        source_url: Some(entry.provenance.source_url.clone()),
    })
}

/// Check platform/architecture/version compatibility for a curated model entry.
pub fn check_entry_compatibility(entry: &ModelEntry) -> Result<(), ModelError> {
    let platform = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        "linux" => "linux",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => other,
    };
    if !entry.platforms.iter().any(|p| p == platform) {
        return Err(ModelError::Incompatible(format!(
            "{} is not published for {platform}",
            entry.id
        )));
    }
    if !entry.architectures.iter().any(|a| a == arch) {
        return Err(ModelError::Incompatible(format!(
            "{} does not support {arch}",
            entry.id
        )));
    }
    if !hewn_core::packs::app_version_supports(hewn_core::APP_VERSION, &entry.min_app_version) {
        return Err(ModelError::Incompatible(format!(
            "{} needs Afterquill {} or newer",
            entry.id, entry.min_app_version
        )));
    }
    Ok(())
}

/// Roll back to the previous working record. The current (possibly bad) record becomes previous.
pub fn rollback_model(paths: &HewnPaths, model_id: &str) -> Result<InstalledModel, ModelError> {
    let _lock = lock_model_store(paths)?;
    rollback_model_locked(paths, model_id)
}

fn rollback_model_locked(paths: &HewnPaths, model_id: &str) -> Result<InstalledModel, ModelError> {
    let previous_path = paths
        .previous_record_path(model_id)
        .map_err(ModelError::InvalidRecord)?;
    let installed_path = paths
        .installed_record_path(model_id)
        .map_err(ModelError::InvalidRecord)?;
    let previous_raw = std::fs::read(&previous_path).map_err(|_| ModelError::NoPreviousVersion(model_id.to_string()))?;
    let previous: InstalledModel =
        serde_json::from_slice(&previous_raw).map_err(|e| ModelError::InvalidRecord(e.to_string()))?;
    verify_record_files(paths, &previous)?;
    let current_raw = std::fs::read(&installed_path).ok();
    if let Some(bytes) = current_raw {
        atomic_write(&previous_path, &bytes).map_err(io_err)?;
    } else {
        let _ = std::fs::remove_file(&previous_path);
    }
    atomic_write(&installed_path, &previous_raw).map_err(io_err)?;
    Ok(previous)
}

fn collect_referenced_shas(paths: &HewnPaths) -> std::collections::HashSet<String> {
    let mut referenced = std::collections::HashSet::new();
    for dir in [paths.installed_dir(), paths.previous_dir()] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(raw) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if let Ok(record) = serde_json::from_str::<InstalledModel>(&raw) {
                for f in record.files {
                    referenced.insert(f.blob_sha256);
                }
            }
        }
    }
    referenced
}

/// Delete unreferenced blobs. Returns how many blob files were removed.
pub fn garbage_collect_blobs(paths: &HewnPaths) -> usize {
    // Fail closed: if the store lock cannot be acquired, remove nothing.
    let Ok(_lock) = lock_model_store(paths) else {
        return 0;
    };
    garbage_collect_blobs_locked(paths)
}

fn garbage_collect_blobs_locked(paths: &HewnPaths) -> usize {
    let referenced = collect_referenced_shas(paths);
    let mut removed = 0;
    let Ok(entries) = std::fs::read_dir(paths.blobs_dir()) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit()) && !referenced.contains(name) {
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// Remove a model completely (installed + previous record) and garbage-collect its blobs.
pub fn remove_model(paths: &HewnPaths, model_id: &str) -> Result<(), ModelError> {
    let _lock = lock_model_store(paths)?;
    remove_model_locked(paths, model_id)
}

fn remove_model_locked(paths: &HewnPaths, model_id: &str) -> Result<(), ModelError> {
    let installed_path = paths
        .installed_record_path(model_id)
        .map_err(ModelError::InvalidRecord)?;
    let previous_path = paths
        .previous_record_path(model_id)
        .map_err(ModelError::InvalidRecord)?;
    let existed = installed_path.exists() || previous_path.exists();
    if !existed {
        return Err(ModelError::NotFound(model_id.to_string()));
    }
    let _ = std::fs::remove_file(&installed_path);
    let _ = std::fs::remove_file(&previous_path);
    garbage_collect_blobs_locked(paths);
    Ok(())
}

/// Create an exclusive, private (0600 on Unix) staging file with a collision-resistant unique
/// name. `create_new(true)` makes creation atomic so concurrent imports or a pre-planted file can
/// never be followed, truncated or shared. The TempGuard removes the staging file on every exit.
fn create_import_staging(paths: &HewnPaths) -> Result<(std::fs::File, TempGuard, PathBuf), ModelError> {
    std::fs::create_dir_all(paths.tmp_dir()).map_err(io_err)?;
    for _ in 0..8 {
        let path = unique_temp_path(&paths.tmp_dir(), "import", Some("tmp"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => {
                let guard = TempGuard::new(path.clone());
                return Ok((file, guard, path));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(e)),
        }
    }
    Err(ModelError::Io("could not allocate a unique import staging file".into()))
}

/// Copy a user-supplied model into the local blob store after validating format and
/// compatibility. It is recorded with `source = imported` and never masquerades as curated.
pub fn import_model(
    paths: &HewnPaths,
    source_path: &Path,
    kind: ModelKind,
    display_name: Option<&str>,
) -> Result<InstalledModel, ModelError> {
    let _lock = lock_model_store(paths)?;
    import_model_locked(paths, source_path, kind, display_name)
}

fn import_model_locked(
    paths: &HewnPaths,
    source_path: &Path,
    kind: ModelKind,
    display_name: Option<&str>,
) -> Result<InstalledModel, ModelError> {
    paths.ensure().map_err(io_err)?;
    let meta = std::fs::metadata(source_path).map_err(|e| {
        ModelError::InvalidFile(format!("cannot read {}: {e}", source_path.display()))
    })?;
    if !meta.is_file() {
        return Err(ModelError::InvalidFile("import path is not a regular file".into()));
    }
    let len = meta.len();
    const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024 * 1024;
    if len > MAX_IMPORT_BYTES {
        return Err(ModelError::InvalidFile("model file is larger than 8 GiB".into()));
    }

    let (prompt_template, runtime, version_label): (Option<String>, &str, String) = match kind {
        ModelKind::Translate => {
            return Err(ModelError::Incompatible(
                "translation models cannot be imported; download the one in Local models".into(),
            ));
        }
        ModelKind::Speech => {
            validate_whisper_bin(source_path).map_err(ModelError::InvalidFile)?;
            (None, "whisper-cli", "user-import".to_string())
        }
        ModelKind::Rewrite => {
            let info = inspect_gguf(source_path).map_err(ModelError::InvalidFile)?;
            let Some(template) = info.prompt_template() else {
                return Err(ModelError::Incompatible(
                    "GGUF chat template is not supported; Afterquill can import ChatML or Llama 3 chat models"
                        .into(),
                ));
            };
            (
                Some(template.as_str().to_string()),
                "llama-cli",
                format!(
                    "user-import ({})",
                    info.architecture.unwrap_or_else(|| "unknown-arch".into())
                ),
            )
        }
    };

    // Copy into a temporary sibling file while hashing, then atomically move into the blob store.
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest as _;
    use std::io::{Read, Write};
    // Exclusive private staging file with a unique name; TempGuard cleans it on error paths.
    let (mut output, staging_guard, tmp) = create_import_staging(paths)?;
    {
        let mut input = std::fs::File::open(source_path).map_err(io_err)?;
        let mut buf = [0u8; 256 * 1024];
        let mut written = 0u64;
        loop {
            let n = input.read(&mut buf).map_err(io_err)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            output.write_all(&buf[..n]).map_err(io_err)?;
            written += n as u64;
            if written > MAX_IMPORT_BYTES {
                return Err(ModelError::InvalidFile("model file is larger than 8 GiB".into()));
            }
        }
        output.sync_all().map_err(io_err)?;
    }
    drop(output);
    let sha = hex::encode(hasher.finalize());
    let blob = paths.blob_path(&sha);
    if blob.exists() {
        // Existing identical blob is reused (dedupe); staging file is removed by the guard.
        drop(staging_guard);
    } else {
        std::fs::rename(&tmp, &blob).map_err(io_err)?;
        // After a successful rename the staging path no longer exists; guard drop is harmless.
        drop(staging_guard);
    }
    let kind_tag = match kind {
        ModelKind::Speech => "speech",
        ModelKind::Rewrite => "rewrite",
        ModelKind::Translate => "translate",
    };
    let id = format!("imported-{kind_tag}-{}", &sha[..12]);
    if let Ok(existing) = load_installed(paths, &id) {
        if existing.files.first().map(|f| f.blob_sha256.as_str()) == Some(sha.as_str()) {
            verify_record_files(paths, &existing)?;
            return Ok(existing);
        }
    }
    let file_name = source_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{id}.bin"));
    let name = display_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            source_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| id.clone())
        });
    let record = InstalledModel {
        id: id.clone(),
        kind,
        display_name: name,
        model_version: version_label,
        source: ModelSource::Imported,
        runtime: runtime.to_string(),
        prompt_template,
        installed_at_unix: now_unix(),
        verified_at_unix: Some(now_unix()),
        manifest_sequence: None,
        files: vec![InstalledFile {
            install_name: file_name.clone(),
            blob_sha256: sha,
            size_bytes: len,
            source_name: file_name,
        }],
        license_name: "User-supplied (license not verified by Afterquill)".into(),
        context_tokens: (kind == ModelKind::Rewrite).then_some(hewn_core::rewrite::REWRITE_CONTEXT_CAP_TOKENS as u32),
        download_size_bytes: len,
        source_url: None,
    };
    record_installed_locked(paths, record)
}

/// Import a speech model from whisper.cpp ggml file; see [`import_model`].
pub fn import_speech_model(paths: &HewnPaths, source: &Path, name: Option<&str>) -> Result<InstalledModel, ModelError> {
    import_model(paths, source, ModelKind::Speech, name)
}

pub fn import_rewrite_model(paths: &HewnPaths, source: &Path, name: Option<&str>) -> Result<InstalledModel, ModelError> {
    import_model(paths, source, ModelKind::Rewrite, name)
}

/// Record a curated model file after its blob was downloaded and verified. Exposed for tests.
pub fn curated_file_from_entry(file: &ModelFile) -> InstalledFile {
    InstalledFile {
        install_name: file.install_name.clone(),
        blob_sha256: file.sha256.clone(),
        size_bytes: file.size_bytes,
        source_name: file.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hewn_core::packs::sha256_hex;
    use crate::catalog::embedded_catalog;

    fn temp_paths(name: &str) -> HewnPaths {
        let dir = std::env::temp_dir().join(format!(
            "hewn-models-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = HewnPaths::new(dir);
        paths.ensure().unwrap();
        paths
    }

    fn fake_whisper_file(paths: &HewnPaths, content: &[u8]) -> (String, u64) {
        let sha = sha256_hex(content);
        let blob = paths.blob_path(&sha);
        std::fs::write(&blob, content).unwrap();
        (sha, content.len() as u64)
    }

    fn record(paths: &HewnPaths, id: &str, content: &[u8]) -> InstalledModel {
        // Pad to >1MiB not needed for store tests; store verifies only hash/size.
        let (sha, size) = fake_whisper_file(paths, content);
        InstalledModel {
            id: id.into(),
            kind: ModelKind::Speech,
            display_name: format!("Model {id}"),
            model_version: "1".into(),
            source: ModelSource::Curated,
            runtime: "whisper-cli".into(),
            prompt_template: None,
            installed_at_unix: 1,
            verified_at_unix: None,
            manifest_sequence: Some(1),
            files: vec![InstalledFile {
                install_name: "m.bin".into(),
                blob_sha256: sha,
                size_bytes: size,
                source_name: "m.bin".into(),
            }],
            license_name: "MIT".into(),
            context_tokens: None,
            download_size_bytes: size,
            source_url: None,
        }
    }

    #[test]
    fn install_verify_dedupe_remove_and_gc() {
        let paths = temp_paths("gc");
        let a1 = record(&paths, "model-a", b"version-one");
        record_installed(&paths, a1.clone()).unwrap();
        let a2 = record(&paths, "model-a", b"version-two");
        record_installed(&paths, a2.clone()).unwrap();
        // Both versions kept (installed + previous), shared blob for model-b deduped.
        assert_eq!(list_installed(&paths).len(), 1);
        assert!(load_previous(&paths, "model-a").is_some());
        assert_eq!(load_previous(&paths, "model-a").unwrap().files[0].blob_sha256, a1.files[0].blob_sha256);
        let b = record(&paths, "model-b", b"version-two");
        record_installed(&paths, b).unwrap();
        // Same content shares one blob file.
        let blob_files = std::fs::read_dir(paths.blobs_dir()).unwrap().count();
        assert_eq!(blob_files, 2, "version-one and shared version-two blobs");

        let verified = verify_model(&paths, "model-a").unwrap();
        assert!(verified.verified_at_unix.is_some());

        remove_model(&paths, "model-b").unwrap();
        // Shared blob is still referenced by model-a.
        assert_eq!(std::fs::read_dir(paths.blobs_dir()).unwrap().count(), 2);
        remove_model(&paths, "model-a").unwrap();
        // Model-a removed with its previous version, all blobs collected.
        assert_eq!(std::fs::read_dir(paths.blobs_dir()).unwrap().count(), 0);
        assert!(matches!(remove_model(&paths, "model-a"), Err(ModelError::NotFound(_))));
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn corrupted_blob_is_detected_and_rollback_restores_previous() {
        let paths = temp_paths("rollback");
        let old = record(&paths, "m", b"old-good-version");
        record_installed(&paths, old.clone()).unwrap();
        let new = record(&paths, "m", b"new-version");
        record_installed(&paths, new.clone()).unwrap();
        // Corrupt the installed (new) blob.
        let new_blob = paths.blob_path(&new.files[0].blob_sha256);
        std::fs::write(&new_blob, b"corrupted").unwrap();
        assert!(matches!(verify_model(&paths, "m"), Err(ModelError::SizeMismatch { .. })));

        let restored = rollback_model(&paths, "m").unwrap();
        assert_eq!(restored.files[0].blob_sha256, old.files[0].blob_sha256);
        verify_model(&paths, "m").unwrap();
        // The corrupt newer record is now in `previous/`; Afterquill refuses to roll back to a record
        // whose files do not verify.
        assert!(matches!(rollback_model(&paths, "m"), Err(ModelError::SizeMismatch { .. }) | Err(ModelError::MissingBlob(_)) | Err(ModelError::Io(_))));
        verify_model(&paths, "m").unwrap();
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn failed_install_keeps_last_working_version() {
        let paths = temp_paths("fail-install");
        let old = record(&paths, "m", b"good");
        record_installed(&paths, old.clone()).unwrap();
        // New record points at a missing blob; install must fail and leave old installed.
        let mut bad = old.clone();
        bad.files[0].blob_sha256 = "b".repeat(64);
        bad.files[0].size_bytes = 10;
        assert!(record_installed(&paths, bad).is_err());
        let installed = load_installed(&paths, "m").unwrap();
        assert_eq!(installed.files[0].blob_sha256, old.files[0].blob_sha256);
        verify_model(&paths, "m").unwrap();
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn import_validates_format_and_keeps_imports_separate() {
        let paths = temp_paths("import");
        let dir = paths.tmp_dir();
        // valid whisper ggml file (magic + padding > 1MiB)
        let mut whisper = Vec::new();
        whisper.extend_from_slice(b"lmgg");
        whisper.extend_from_slice(&vec![0u8; 1024 * 1024 + 16]);
        let whisper_path = dir.join("my-speech.bin");
        std::fs::write(&whisper_path, &whisper).unwrap();
        let imported = import_speech_model(&paths, &whisper_path, Some("My local whisper")).unwrap();
        assert!(imported.id.starts_with("imported-speech-"));
        assert_eq!(imported.source, ModelSource::Imported);
        assert_eq!(imported.display_name, "My local whisper");
        assert_eq!(imported.manifest_sequence, None);
        verify_model(&paths, &imported.id).unwrap();
        // Re-importing the same bytes returns the existing record without duplicating blobs.
        let again = import_speech_model(&paths, &whisper_path, None).unwrap();
        assert_eq!(again.id, imported.id);

        // Invalid file is rejected and nothing is recorded.
        let bad_path = dir.join("bad.bin");
        std::fs::write(&bad_path, b"not a model").unwrap();
        assert!(matches!(import_speech_model(&paths, &bad_path, None), Err(ModelError::InvalidFile(_))));
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn imports_never_silently_replace_the_active_model() {
        fn candidate(id: &str, display: &str, source: ModelSource, kind: ModelKind, installed_at: u64) -> InstalledModel {
            InstalledModel {
                id: id.into(),
                kind,
                display_name: display.into(),
                model_version: "1".into(),
                source,
                runtime: if kind == ModelKind::Speech { "whisper-cli".into() } else { "llama-completion".into() },
                prompt_template: None,
                installed_at_unix: installed_at,
                verified_at_unix: None,
                manifest_sequence: (source == ModelSource::Curated).then_some(1),
                files: vec![],
                license_name: "test".into(),
                context_tokens: None,
                download_size_bytes: 1,
                source_url: None,
            }
        }
        let mut models = vec![
            candidate("whisper-small-q5_1", "Whisper Small", ModelSource::Curated, ModelKind::Speech, 10),
            // Imports whose display names sort before the curated model must not take over.
            candidate("imported-speech-aaa", "AAA local whisper", ModelSource::Imported, ModelKind::Speech, 5),
            candidate("imported-speech-zzz", "ZZZ local whisper", ModelSource::Imported, ModelKind::Speech, 20),
        ];
        let active = select_active_model(&models, ModelKind::Speech).unwrap();
        assert_eq!(active.id, "whisper-small-q5_1");
        assert_eq!(active.source, ModelSource::Curated);

        // Rewrite imports behave the same when a curated rewrite model exists.
        models.push(candidate("smollm2-360m-instruct-q4km", "SmolLM2", ModelSource::Curated, ModelKind::Rewrite, 10));
        models.push(candidate("imported-rewrite-aaa", "AAA user model", ModelSource::Imported, ModelKind::Rewrite, 1));
        assert_eq!(select_active_model(&models, ModelKind::Rewrite).unwrap().id, "smollm2-360m-instruct-q4km");

        // With only imports, the oldest installed import stays active when a newer one is added.
        let imports_only = vec![
            candidate("imported-speech-b", "A better-named import", ModelSource::Imported, ModelKind::Speech, 30),
            candidate("imported-speech-a", "Z older import", ModelSource::Imported, ModelKind::Speech, 10),
        ];
        assert_eq!(select_active_model(&imports_only, ModelKind::Speech).unwrap().id, "imported-speech-a");

        // The optional large model never takes over, except for languages that need it.
        models.push(candidate(LARGE_SPEECH_MODEL_ID, "Whisper Large", ModelSource::Curated, ModelKind::Speech, 40));
        let speech = |models: &[InstalledModel], language| select_speech_model(models, language, SpeechTask::Transcribe).unwrap().id;
        for language in [SpokenLanguage::En, SpokenLanguage::Fr, SpokenLanguage::Ja, SpokenLanguage::Auto] {
            assert_eq!(speech(&models, language), "whisper-small-q5_1", "{language:?}");
        }
        for language in [SpokenLanguage::Kn, SpokenLanguage::Hi, SpokenLanguage::Ta, SpokenLanguage::Ur] {
            assert_eq!(speech(&models, language), LARGE_SPEECH_MODEL_ID, "{language:?}");
        }
        // Alone, it serves every language.
        let large_only = [models.last().unwrap().clone()];
        assert_eq!(speech(&large_only, SpokenLanguage::En), LARGE_SPEECH_MODEL_ID);
        // Next to an imported model, it still serves only the languages that need it.
        let with_import = [large_only[0].clone(), candidate("imported-x", "Mine", ModelSource::Imported, ModelKind::Speech, 1)];
        assert_eq!(speech(&with_import, SpokenLanguage::En), "imported-x");
        assert_eq!(speech(&with_import, SpokenLanguage::Kn), LARGE_SPEECH_MODEL_ID);
        // An imported model cannot write English from other languages, so the large one does it.
        let english = |models: &[InstalledModel], language| {
            select_speech_model(models, language, SpeechTask::TranslateToEnglish).unwrap().id
        };
        for language in [SpokenLanguage::Fr, SpokenLanguage::Auto] {
            assert_eq!(english(&with_import, language), LARGE_SPEECH_MODEL_ID, "{language:?}");
            assert_eq!(english(&with_import[1..], language), "imported-x", "{language:?}");
            assert_eq!(english(&models, language), "whisper-small-q5_1", "{language:?}");
        }
        models.pop();
        assert_eq!(speech(&models, SpokenLanguage::Kn), "whisper-small-q5_1");

        // Removing the curated model intentionally promotes an import instead of leaving none.
        models.retain(|m| m.id != "whisper-small-q5_1");
        let fallback = select_active_model(&models, ModelKind::Speech).unwrap();
        assert_eq!(fallback.source, ModelSource::Imported);
        assert_eq!(fallback.installed_at_unix, 5);
    }

    #[test]
    fn import_staging_is_unique_exclusive_private_and_cleaned() {
        let paths = temp_paths("staging");
        let (f1, g1, p1) = create_import_staging(&paths).unwrap();
        let (f2, g2, p2) = create_import_staging(&paths).unwrap();
        assert_ne!(p1, p2, "concurrent import staging paths must be unique");
        assert!(p1.exists() && p2.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p1).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&p2).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // The staging file is created exclusively: a second create_new on the same path fails
        // rather than sharing/truncating it.
        let exclusive = std::fs::OpenOptions::new().write(true).create_new(true).open(&p1);
        assert!(exclusive.is_err(), "staging path must be exclusive");
        drop(f1);
        drop(f2);
        assert!(p1.exists() && p2.exists(), "files stay until guard drop");
        drop(g1);
        drop(g2);
        assert!(!p1.exists() && !p2.exists(), "TempGuard removes staging files");
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn concurrent_imports_do_not_collide() {
        let paths = temp_paths("concurrent-import");
        let dir = paths.root.join("fixtures");
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths_a = Vec::new();
        let mut paths_b = Vec::new();
        for (target, fill) in [(&mut paths_a, 0x11u8), (&mut paths_b, 0x22u8)] {
            let mut data = Vec::with_capacity(1024 * 1024 + 64);
            data.extend_from_slice(b"lmgg");
            data.extend(std::iter::repeat(fill).take(1024 * 1024 + 32));
            let p = dir.join(format!("import-fixture-{fill}.bin"));
            std::fs::write(&p, data).unwrap();
            target.push(p);
        }
        let a = paths_a[0].clone();
        let b = paths_b[0].clone();
        let pa = paths.clone();
        let pb = paths.clone();
        let ta = std::thread::spawn(move || import_speech_model(&pa, &a, Some("Import A")));
        let tb = std::thread::spawn(move || import_speech_model(&pb, &b, Some("Import B")));
        let ma = ta.join().unwrap().expect("import A");
        let mb = tb.join().unwrap().expect("import B");
        assert_ne!(ma.id, mb.id);
        assert_ne!(ma.files[0].blob_sha256, mb.files[0].blob_sha256);
        verify_model(&paths, &ma.id).unwrap();
        verify_model(&paths, &mb.id).unwrap();
        // staging files cleaned
        let leftovers = std::fs::read_dir(paths.tmp_dir()).map(|rd| rd.flatten().count()).unwrap_or(0);
        assert_eq!(leftovers, 0, "no staging or fixture files may remain in the tmp dir");
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn model_store_lock_serializes_transactions_across_handles_and_waits() {
        use std::sync::mpsc;
        use std::time::Duration;

        let paths = temp_paths("store-lock");
        let m = record(&paths, "m", b"locked-model-bytes");
        record_installed(&paths, m.clone()).unwrap();

        let held = lock_model_store(&paths).unwrap();
        // A separate open handle (as another CLI/desktop process would have) sees the lock held.
        let probe = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(paths.model_store_lock_path())
            .unwrap();
        assert!(probe.try_lock().is_err(), "store lock must be exclusively held");

        // A public transaction waits for the lock instead of racing the holder.
        let (tx, rx) = mpsc::channel();
        let paths_thread = paths.clone();
        let worker = std::thread::spawn(move || {
            let result = verify_model(&paths_thread, "m");
            let _ = tx.send(result);
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(150)).is_err(),
            "verify_model must block while another handle holds the store lock"
        );

        drop(held);
        let result = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("verify_model must complete once the lock is released");
        assert!(result.is_ok(), "verify_model after lock release: {result:?}");
        worker.join().unwrap();
        // The lock is released again when the transaction finishes.
        assert!(probe.try_lock().is_ok(), "store lock must be free after verify_model returns");
        drop(probe);

        // The lock file is owner-private when created, like other Afterquill state files.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(paths.model_store_lock_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn embedded_catalog_is_signed_and_validated() {
        let verified = embedded_catalog().expect("embedded catalog must verify");
        assert!(!verified.catalog.models.is_empty());
        let kinds: Vec<ModelKind> = verified.catalog.models.iter().map(|m| m.kind).collect();
        assert!(kinds.contains(&ModelKind::Speech));
        assert!(kinds.contains(&ModelKind::Rewrite));
        for entry in &verified.catalog.models {
            // Curated entries must be compatible with this build on the current platform.
            check_entry_compatibility(entry).unwrap();
        }
    }
}
