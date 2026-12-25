//! One dictation from a WAV file to text: choose the speech model, transcribe or translate, and
//! use the local translation model for languages Whisper cannot turn into English itself.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use hewn_core::lang::restore_telugu_script;
use hewn_core::packs::ModelKind;
use hewn_core::render::SpeechPath;
use hewn_core::translate::{build_translation_prompt, TRANSLATE_DEADLINE_MS};
use hewn_core::SpokenLanguage;
use serde::Serialize;

use crate::models::{
    active_model_for, is_large_speech_model, speech_model_for, standard_speech_model, supports_english_translation,
    InstalledModel,
};
use crate::paths::HewnPaths;
use crate::speech_helper::{transcribe_speech, WarmSpeechManager};
use crate::speech_windows;
use crate::store::load_glossary;
use crate::workers::{
    translate_with_llama, SpeechTask, TranscriptionOutput, TranscriptionTimings, WorkerError, LLAMA_BIN,
};

/// The large model is several times slower, above all on a CPU without a supported GPU.
const LARGE_MODEL_TIMEOUT: Duration = Duration::from_secs(300);

/// Workers and limits shared by the steps of one dictation.
pub struct DictationWorkers<'a> {
    pub paths: &'a HewnPaths,
    pub whisper_cli: PathBuf,
    /// Set only when the warm helper is enabled and available.
    pub helper: Option<(PathBuf, &'a WarmSpeechManager)>,
    pub llama_cli: Option<PathBuf>,
    /// Limit for the standard speech model.
    pub timeout: Duration,
    pub cancel: &'a AtomicBool,
}

/// `task` is what `text` really is: a failed translation comes back as a transcription, so the
/// words are never lost.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationOutput {
    pub text: String,
    pub detected_language: Option<String>,
    pub elapsed_ms: u64,
    pub model_id: String,
    pub task: SpeechTask,
    pub timings: TranscriptionTimings,
    /// The transcript behind a translation made by the local translation model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_error: Option<String>,
}

impl DictationOutput {
    pub fn speech_path(&self) -> SpeechPath {
        speech_path(self.task, &self.model_id, self.source_text.is_some())
    }
}

pub fn speech_path(task: SpeechTask, model_id: &str, text_translated: bool) -> SpeechPath {
    let large_model = model_id == crate::models::LARGE_SPEECH_MODEL_ID;
    match task {
        SpeechTask::Transcribe => SpeechPath::Transcribed { large_model },
        SpeechTask::TranslateToEnglish if text_translated => SpeechPath::TextTranslated,
        SpeechTask::TranslateToEnglish => SpeechPath::WhisperTranslated { large_model },
    }
}

/// `model` comes from [`speech_model_for`]. Auto may switch to the large model on the way.
pub fn transcribe_dictation(
    workers: &DictationWorkers,
    model: InstalledModel,
    wav: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
) -> Result<DictationOutput, WorkerError> {
    let mut model = model;
    let can_translate_text =
        workers.llama_cli.is_some() && active_model_for(workers.paths, ModelKind::Translate).is_some();
    // Whisper's own English is weak for some languages. Transcribe those, then translate the text.
    // The small model's transcripts of them are too rough to translate.
    let task_for = |spoken: SpokenLanguage, model: &InstalledModel| {
        let translate_after = can_translate_text
            && is_large_speech_model(model)
            && !spoken.large_translation_is_reliable();
        if translate_after { SpeechTask::Transcribe } else { task }
    };
    let mut speech_task = task_for(language, &model);
    let mut output = match run_speech_model(workers, &model, wav, language, speech_task) {
        // The large model can run out of time or memory. A rough transcript is better than none,
        // and the languages that need the large model then open in Review.
        Err(error) if is_large_speech_model(&model) && worth_retrying(&error) => {
            let standard = standard_speech_model(workers.paths)
                .filter(|m| task == SpeechTask::Transcribe || supports_english_translation(m));
            let Some(standard) = standard else { return Err(error) };
            model = standard;
            speech_task = task;
            run_speech_model(workers, &model, wav, language, speech_task)?
        }
        result => result?,
    };

    if language == SpokenLanguage::Auto && !is_large_speech_model(&model) {
        // Auto starts on the fast model. Repeat with the large one when it hears a language it
        // is bad at, and let the large model detect the language again.
        let heard = output.detected_language.as_deref().and_then(SpokenLanguage::from_bcp47);
        let better = heard
            .and_then(|heard| speech_model_for(workers.paths, heard))
            .filter(is_large_speech_model);
        if let (Some(heard), Some(large)) = (heard, better) {
            let large_task = task_for(heard, &large);
            match run_speech_model(workers, &large, wav, language, large_task) {
                Ok(better) => (output, model, speech_task) = (better, large, large_task),
                Err(WorkerError::Cancelled) => return Err(WorkerError::Cancelled),
                // Keep the words that the standard model already heard.
                Err(_) => {}
            }
        }
        // The first pass could not know that this language needs short windows.
        let heard = output.detected_language.as_deref().and_then(SpokenLanguage::from_bcp47);
        if let Some(heard) = heard.filter(|h| !is_large_speech_model(&model) && h.fills_speech_windows()) {
            if speech_task == SpeechTask::Transcribe {
                match run_in_windows(workers, &model, wav, heard) {
                    Ok(Some(complete)) => {
                        output = TranscriptionOutput { detected_language: output.detected_language, ..complete }
                    }
                    Err(WorkerError::Cancelled) => return Err(WorkerError::Cancelled),
                    Ok(None) | Err(_) => {}
                }
            }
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
        if let Some((_, helper)) = workers.helper.as_ref().filter(|_| short_of_memory()) {
            helper.release();
        }
        let started = Instant::now();
        match translate_text(workers, &result.text, spoken, SpokenLanguage::En) {
            Ok(english) => result.source_text = Some(std::mem::replace(&mut result.text, english)),
            Err(WorkerError::Cancelled) => return Err(WorkerError::Cancelled),
            Err(error) => {
                result.task = SpeechTask::Transcribe;
                result.translation_error = Some(error.to_string());
            }
        }
        result.elapsed_ms += started.elapsed().as_millis() as u64;
    }
    Ok(result)
}

/// Transcribe a long recording in pieces. `None` when it is short enough for one pass.
fn run_in_windows(
    workers: &DictationWorkers,
    model: &InstalledModel,
    wav: &Path,
    language: SpokenLanguage,
) -> Result<Option<TranscriptionOutput>, WorkerError> {
    let windows = speech_windows::split(wav).map_err(|e| WorkerError::TempFile(e.to_string()))?;
    let deadline = Instant::now() + speech_timeout(workers, model);
    let mut language = language;
    let mut whole: Option<TranscriptionOutput> = None;
    for (_, window) in &windows {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(WorkerError::TimedOut);
        }
        match run_once(workers, model, window, language, SpeechTask::Transcribe, left) {
            Ok(part) => {
                // Later windows must not switch to a similar language.
                if language == SpokenLanguage::Auto {
                    language = part.detected_language.as_deref().and_then(SpokenLanguage::from_bcp47).unwrap_or(language);
                }
                match whole.as_mut() {
                    Some(whole) => {
                        whole.text.push(' ');
                        whole.text.push_str(&part.text);
                        whole.elapsed_ms += part.elapsed_ms;
                        whole.timings.worker_ms += part.timings.worker_ms;
                        whole.timings.fallback_from_helper |= part.timings.fallback_from_helper;
                    }
                    None => whole = Some(part),
                }
            }
            // A cough or a noise between two sentences.
            Err(WorkerError::InvalidOutput(_)) => {}
            Err(error) => return Err(error),
        }
    }
    if !windows.is_empty() && whole.is_none() {
        return Err(WorkerError::InvalidOutput("no speech was recognized; nothing was inserted".into()));
    }
    Ok(whole)
}

fn speech_timeout(workers: &DictationWorkers, model: &InstalledModel) -> Duration {
    if is_large_speech_model(model) {
        workers.timeout.max(LARGE_MODEL_TIMEOUT)
    } else {
        workers.timeout
    }
}

fn worth_retrying(error: &WorkerError) -> bool {
    // No sandbox and no speech stay the same with another model.
    !matches!(error, WorkerError::Cancelled | WorkerError::Isolation(_) | WorkerError::InvalidOutput(_))
}

/// The large speech model (2.5 GB) and the translation model (4.6 GB) do not both fit in 8 GB.
/// Unloading the first makes the next dictation start slower, so only do it when needed.
fn short_of_memory() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: sysconf has no preconditions. It returns -1 on failure.
        let (pages, size) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
        pages <= 0 || size <= 0 || (pages as u64).saturating_mul(size as u64) < 12 << 30
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn run_speech_model(
    workers: &DictationWorkers,
    model: &InstalledModel,
    wav: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
) -> Result<TranscriptionOutput, WorkerError> {
    // The large model on Auto runs only after the standard one heard a language that needs it.
    let needs_windows = language.fills_speech_windows() || (language == SpokenLanguage::Auto && is_large_speech_model(model));
    if task == SpeechTask::Transcribe && needs_windows {
        if let Some(output) = run_in_windows(workers, model, wav, language)? {
            return Ok(output);
        }
    }
    run_once(workers, model, wav, language, task, speech_timeout(workers, model))
}

fn run_once(
    workers: &DictationWorkers,
    model: &InstalledModel,
    wav: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
    timeout: Duration,
) -> Result<TranscriptionOutput, WorkerError> {
    let model_path = model
        .primary_path(workers.paths)
        .map_err(|e| WorkerError::NotAvailable(e.to_string()))?;
    transcribe_speech(
        &workers.whisper_cli,
        workers.helper.as_ref().map(|(bin, _)| bin.as_path()),
        workers.helper.as_ref().map(|(_, manager)| *manager),
        &model.id,
        &model_path,
        wav,
        language,
        task,
        timeout,
        workers.cancel,
    )
}

fn translate_text(
    workers: &DictationWorkers,
    text: &str,
    source: SpokenLanguage,
    target: SpokenLanguage,
) -> Result<String, WorkerError> {
    let llama_cli = workers.llama_cli.as_deref().ok_or_else(|| WorkerError::NotAvailable(LLAMA_BIN.into()))?;
    translate_locally(workers.paths, llama_cli, text, source, target, workers.cancel)
}

/// Translate text with the installed translation model, keeping glossary terms unchanged.
pub fn translate_locally(
    paths: &HewnPaths,
    llama_cli: &Path,
    text: &str,
    source: SpokenLanguage,
    target: SpokenLanguage,
    cancel: &AtomicBool,
) -> Result<String, WorkerError> {
    let model = active_model_for(paths, ModelKind::Translate).ok_or_else(|| {
        WorkerError::NotAvailable("the local translation model; download it in Local models".into())
    })?;
    let model_path = model.primary_path(paths).map_err(|e| WorkerError::NotAvailable(e.to_string()))?;
    // Only terms that occur here; a long list would crowd out a small model's instructions.
    let terms: Vec<String> = load_glossary(paths)
        .unwrap_or_default()
        .entries
        .into_iter()
        .map(|e| e.term)
        .filter(|term| !term.trim().is_empty() && text.contains(term.trim()))
        .collect();
    let prompt = build_translation_prompt(text, source, target, &terms)
        .map_err(|e| WorkerError::InvalidOutput(e.to_string()))?;
    let _ = paths.ensure();
    translate_with_llama(
        llama_cli,
        &model_path,
        &prompt,
        target,
        &paths.tmp_dir(),
        Duration::from_millis(TRANSLATE_DEADLINE_MS),
        cancel,
    )
}
