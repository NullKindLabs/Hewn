//! One dictation from a WAV file to text: choose the speech model, transcribe or translate, and
//! use the local translation model for languages Whisper cannot turn into English itself.

use std::collections::VecDeque;
use std::ops::Range;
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
use crate::speech_windows::Recording;
use crate::store::load_glossary;
use crate::temp::TempGuard;
use crate::workers::{
    translate_with_llama, SpeechTask, TranscriptionOutput, TranscriptionTimings, WorkerError, LLAMA_BIN,
};

/// Limit for all speech passes of one dictation together, plus the length of the recording. The
/// large model is several times slower, above all on a CPU without a supported GPU.
const SPEECH_TIMEOUT: Duration = Duration::from_secs(180);

/// In the last fifth of that time only the standard model runs, if the large one did not finish.
const FALLBACK_SHARE: u32 = 5;

/// The helper ends a text with this when Whisper stopped before the end of the speech. A character
/// that Whisper wrote only half of gives the same.
const CUT_OFF: char = '\u{FFFD}';

const INCOMPLETE: &str = "Some words may be missing, because a part of the recording could not be transcribed.";
const FELL_BACK: &str = "The large speech model did not finish, so a less accurate model was used.";

/// Workers and limits shared by the steps of one dictation.
pub struct DictationWorkers<'a> {
    pub paths: &'a HewnPaths,
    pub whisper_cli: PathBuf,
    /// Set only when the warm helper is enabled and available.
    pub helper: Option<(PathBuf, &'a WarmSpeechManager)>,
    pub llama_cli: Option<PathBuf>,
    /// Limit for one pass of the standard speech model.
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
    /// Why the user must check the text before it is pasted, in words for the user.
    #[serde(rename = "reviewReason", skip_serializing_if = "Option::is_none")]
    pub needs_review: Option<String>,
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
    let started = Instant::now();
    let speech = Speech::new(workers, wav);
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
    let mut large_failed = false;
    let mut translation_error = None;
    let mut heard = match speech.transcribe(&model, language, language, task_for(language, &model)) {
        // The large model can run out of time or memory. A rough transcript is better than none.
        Err(error) if is_large_speech_model(&model) && worth_retrying(&error) => {
            let Some(standard) = &speech.standard else { return Err(error) };
            large_failed = true;
            let mut standard_task = task;
            if task == SpeechTask::TranslateToEnglish && !supports_english_translation(standard) {
                standard_task = SpeechTask::Transcribe;
                translation_error = Some(format!("{}. {} cannot translate", error.reason(), standard.display_name));
            }
            let mut heard = speech.transcribe(standard, language, language, standard_task)?;
            heard.review = heard.review.or(Some(FELL_BACK));
            heard
        }
        result => result?,
    };

    if language == SpokenLanguage::Auto {
        // The first pass was a whole one that only had to find the language. Repeat it when that
        // language needs the large model, a separate translation or short windows.
        if let Some(spoken) = heard.language() {
            let large = speech_model_for(workers.paths, spoken, task)
                .filter(|large| is_large_speech_model(large) && !large_failed);
            let same = heard.model.clone();
            let same_task = if translation_error.is_some() { heard.task } else { task_for(spoken, &same) };
            let mut attempts: Vec<_> = large.map(|large| (task_for(spoken, &large), large)).into_iter().collect();
            if !attempts.iter().any(|(_, model)| model.id == same.id) {
                attempts.push((same_task, same));
            }
            for (next_task, next) in attempts {
                let is_new = next.id != heard.model.id || next_task != heard.task;
                if !is_new && !speech.needs_windows(spoken, next_task) {
                    break;
                }
                match speech.transcribe(&next, language, spoken, next_task) {
                    Ok(mut better) => {
                        better.output.detected_language =
                            better.output.detected_language.or(heard.output.detected_language);
                        if large_failed {
                            better.review = better.review.or(Some(FELL_BACK));
                        }
                        heard = better;
                        break;
                    }
                    Err(WorkerError::Cancelled) => return Err(WorkerError::Cancelled),
                    // Keep the words of the first pass, but it is known to be worse.
                    Err(_) if is_new => {
                        large_failed = true;
                        heard.review = heard.review.or(Some(FELL_BACK));
                    }
                    Err(_) => heard.review = Some(INCOMPLETE),
                }
            }
        }
    }

    let spoken = heard.language().unwrap_or(language);
    if spoken == SpokenLanguage::Te && heard.task == SpeechTask::Transcribe {
        heard.output.text = restore_telugu_script(&heard.output.text);
    }
    let mut result = DictationOutput {
        text: heard.output.text,
        detected_language: heard.output.detected_language,
        elapsed_ms: 0,
        model_id: heard.model.id,
        task: if translation_error.is_some() { heard.task } else { task },
        timings: heard.output.timings,
        source_text: None,
        translation_error,
        needs_review: heard.review.map(str::to_string),
    };
    if heard.task != result.task && spoken != SpokenLanguage::En {
        match translate_text(workers, &result.text, spoken, SpokenLanguage::En) {
            Ok(english) => result.source_text = Some(std::mem::replace(&mut result.text, english)),
            Err(WorkerError::Cancelled) => return Err(WorkerError::Cancelled),
            Err(error) => {
                result.task = SpeechTask::Transcribe;
                result.translation_error = Some(error.reason());
            }
        }
    }
    result.elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(result)
}

/// What one model, or two after a failure, heard in the recording.
struct Heard {
    output: TranscriptionOutput,
    /// The less accurate one, if two models wrote the text.
    model: InstalledModel,
    task: SpeechTask,
    review: Option<&'static str>,
}

impl Heard {
    fn language(&self) -> Option<SpokenLanguage> {
        self.output.detected_language.as_deref().and_then(SpokenLanguage::from_bcp47)
    }
}

/// The recording of one dictation and the time left for it.
struct Speech<'a> {
    workers: &'a DictationWorkers<'a>,
    wav: &'a Path,
    recording: Option<Recording>,
    /// Used when the large model fails.
    standard: Option<InstalledModel>,
    deadline: Instant,
    fallback_time: Duration,
}

impl<'a> Speech<'a> {
    fn new(workers: &'a DictationWorkers<'a>, wav: &'a Path) -> Self {
        let recording = Recording::open(wav);
        let standard = standard_speech_model(workers.paths);
        let limit = SPEECH_TIMEOUT + recording.as_ref().map(Recording::duration).unwrap_or_default();
        let fallback_time = if standard.is_some() { limit / FALLBACK_SHARE } else { Duration::ZERO };
        Self { workers, wav, recording, standard, deadline: Instant::now() + limit, fallback_time }
    }

    fn needs_windows(&self, spoken: SpokenLanguage, task: SpeechTask) -> bool {
        task == SpeechTask::Transcribe && spoken.fills_speech_windows() && self.recording.as_ref().is_some_and(Recording::is_long)
    }

    /// Whisper gets `language` for the whole recording. `spoken` is the best knowledge about it: a
    /// short window must not set the language for all others.
    fn transcribe(
        &self,
        model: &InstalledModel,
        language: SpokenLanguage,
        spoken: SpokenLanguage,
        task: SpeechTask,
    ) -> Result<Heard, WorkerError> {
        let mut review = None;
        if self.needs_windows(spoken, task) {
            let recording = self.recording.as_ref().expect("needs_windows checked it");
            match write_windows(recording, recording.windows()) {
                Ok(windows) => return self.transcribe_windows(recording, windows, model, spoken, task),
                // The disk is full. One pass can lose words, but not all of them.
                Err(_) => review = Some(INCOMPLETE),
            }
        }
        let mut output = self.run(model, self.wav, language, task)?;
        if output.text.ends_with(CUT_OFF) {
            // Very fluent speech fills even a short recording.
            let shorter = self
                .recording
                .as_ref()
                .filter(|recording| review.is_none() && !recording.is_long() && task == SpeechTask::Transcribe)
                .and_then(|recording| Some((recording, write_shorter_windows(recording, &recording.whole())?)));
            let spoken = output.detected_language.as_deref().and_then(SpokenLanguage::from_bcp47).unwrap_or(spoken);
            if let Some((recording, windows)) = shorter.filter(|_| spoken != SpokenLanguage::Auto) {
                match self.transcribe_windows(recording, windows, model, spoken, task) {
                    Ok(mut heard) => {
                        heard.output.detected_language = output.detected_language;
                        return Ok(heard);
                    }
                    Err(WorkerError::Cancelled) => return Err(WorkerError::Cancelled),
                    Err(_) => {}
                }
            }
            output.text = without_cut_off(&output.text);
            review = Some(INCOMPLETE);
        }
        Ok(Heard { output, model: model.clone(), task, review })
    }

    /// Transcribe the windows in order. A window that fails never discards the finished ones.
    fn transcribe_windows(
        &self,
        recording: &Recording,
        mut windows: VecDeque<Window>,
        model: &InstalledModel,
        language: SpokenLanguage,
        task: SpeechTask,
    ) -> Result<Heard, WorkerError> {
        let mut heard: Option<Heard> = None;
        let mut model = model;
        let (mut review, mut failure) = (None, None);
        while let Some((window, file)) = windows.pop_front() {
            let mut output = match self.run(model, &file.1, language, task) {
                Ok(output) => output,
                // A cough or a noise between two sentences.
                Err(WorkerError::NoSpeech) => continue,
                Err(error) if !worth_retrying(&error) => return Err(error),
                Err(error) => {
                    let standard = self.standard.as_ref().filter(|_| is_large_speech_model(model));
                    if standard.is_some() && heard.is_none() {
                        // Nothing to keep yet: the caller chooses how to use the standard model.
                        return Err(error);
                    }
                    if let Some(standard) = standard {
                        // The large model would probably fail again, for lack of memory or time.
                        model = standard;
                        review = review.or(Some(FELL_BACK));
                        windows.push_front((window, file));
                    } else {
                        review = Some(INCOMPLETE);
                        failure = Some(error);
                    }
                    continue;
                }
            };
            if output.text.ends_with(CUT_OFF) {
                // This speaker probably fills the next windows as well.
                if let Some(shorter) = write_shorter_windows(recording, &window) {
                    windows = shorter;
                    continue;
                }
                output.text = without_cut_off(&output.text);
                review = Some(INCOMPLETE);
            }
            match heard.as_mut() {
                Some(heard) => {
                    heard.model = model.clone();
                    let whole = &mut heard.output;
                    whole.text.push(' ');
                    whole.text.push_str(&output.text);
                    whole.timings.worker_ms += output.timings.worker_ms;
                    whole.timings.fallback_from_helper |= output.timings.fallback_from_helper;
                }
                None => heard = Some(Heard { output, model: model.clone(), task, review: None }),
            }
        }
        let mut heard = heard.ok_or(failure.unwrap_or(WorkerError::NoSpeech))?;
        heard.review = review;
        Ok(heard)
    }

    fn time_for(&self, model: &InstalledModel) -> Duration {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if is_large_speech_model(model) {
            left.saturating_sub(self.fallback_time)
        } else {
            left.min(self.workers.timeout)
        }
    }

    fn run(
        &self,
        model: &InstalledModel,
        wav: &Path,
        language: SpokenLanguage,
        task: SpeechTask,
    ) -> Result<TranscriptionOutput, WorkerError> {
        let timeout = self.time_for(model);
        if timeout.is_zero() {
            return Err(WorkerError::TimedOut);
        }
        let workers = self.workers;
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
}

/// A part of the recording and its file.
type Window = (Range<usize>, (TempGuard, PathBuf));

fn write_windows(recording: &Recording, windows: Vec<Range<usize>>) -> std::io::Result<VecDeque<Window>> {
    windows.into_iter().map(|window| recording.write(&window).map(|file| (window, file))).collect()
}

/// `None` when the window is too short to split, or when the disk is full.
fn write_shorter_windows(recording: &Recording, window: &Range<usize>) -> Option<VecDeque<Window>> {
    write_windows(recording, recording.shorter_windows(window)?).ok()
}

fn without_cut_off(text: &str) -> String {
    text.trim_end_matches(|c: char| c == CUT_OFF || c.is_whitespace()).to_string()
}

fn worth_retrying(error: &WorkerError) -> bool {
    // No sandbox and no speech stay the same with another model.
    !matches!(error, WorkerError::Cancelled | WorkerError::Isolation(_) | WorkerError::NoSpeech)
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

fn translate_text(
    workers: &DictationWorkers,
    text: &str,
    source: SpokenLanguage,
    target: SpokenLanguage,
) -> Result<String, WorkerError> {
    let llama_cli = workers.llama_cli.as_deref().ok_or_else(|| WorkerError::NotAvailable(LLAMA_BIN.into()))?;
    let helper = workers.helper.as_ref().map(|(_, manager)| *manager);
    translate_locally(workers.paths, llama_cli, helper, text, source, target, workers.cancel)
}

/// Translate text with the installed translation model, keeping glossary terms unchanged. `helper`
/// is unloaded first on computers with little memory.
pub fn translate_locally(
    paths: &HewnPaths,
    llama_cli: &Path,
    helper: Option<&WarmSpeechManager>,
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
    if let Some(helper) = helper.filter(|_| short_of_memory()) {
        helper.release();
    }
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

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    use crate::models::{InstalledFile, ModelSource, ENGLISH_TRANSLATION_MODEL_ID, LARGE_SPEECH_MODEL_ID};

    const IMPORT: &str = "imported-x";
    /// Long enough for three windows or more.
    const LONG: usize = 24;

    /// A data folder with fake models and a fake whisper-cli.
    struct Fake {
        paths: HewnPaths,
        cancel: AtomicBool,
    }

    impl Fake {
        /// `script` decides what each run prints. It sees the model id `$m`, the language `$l`, the
        /// file `$f` ("window-..." or "capture.wav"), and the number of this run `$n`.
        fn new(name: &str, models: &[&str], seconds: usize, script: &str) -> Self {
            let root = std::env::temp_dir().join(format!("hewn-dictation-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let paths = HewnPaths::new(&root);
            paths.ensure().unwrap();
            for id in models {
                std::fs::write(paths.blob_path(id), b"model").unwrap();
                let record = serde_json::to_vec(&installed(id)).unwrap();
                std::fs::write(paths.installed_record_path(id).unwrap(), record).unwrap();
            }
            let cli = root.join("whisper-cli");
            let script = format!(
                "#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -m) m=${{2##*/}};; -f) p=$2; f=${{2##*/}};; -l) l=$2;; -tr) t=en;; esac; shift; done\n\
                 echo \"$m $l ${{f%%-*}} $t\" >> '{log}'\nn=$(($(wc -l < '{log}')))\n{script}\n",
                log = root.join("log").display()
            );
            std::fs::write(&cli, script).unwrap();
            std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
            let samples: Vec<i16> = (0..seconds * 16_000).map(|i| if i % 2 == 0 { 8_000 } else { -8_000 }).collect();
            std::fs::create_dir_all(root.join("audio")).unwrap();
            std::fs::write(root.join("audio/capture.wav"), crate::speech_windows::wav_bytes(&samples)).unwrap();
            Self { paths, cancel: AtomicBool::new(false) }
        }

        fn workers(&self) -> DictationWorkers<'_> {
            DictationWorkers {
                paths: &self.paths,
                whisper_cli: self.paths.root.join("whisper-cli"),
                helper: None,
                llama_cli: None,
                timeout: Duration::from_secs(20),
                cancel: &self.cancel,
            }
        }

        fn wav(&self) -> PathBuf {
            self.paths.root.join("audio/capture.wav")
        }

        fn dictate(&self, language: SpokenLanguage, task: SpeechTask) -> DictationOutput {
            let model = speech_model_for(&self.paths, language, task).unwrap();
            transcribe_dictation(&self.workers(), model, &self.wav(), language, task).unwrap()
        }

        /// One "model language file task" line for each run.
        fn runs(&self) -> Vec<String> {
            std::fs::read_to_string(self.paths.root.join("log")).unwrap().lines().map(str::to_string).collect()
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.paths.root);
        }
    }

    fn installed(id: &str) -> InstalledModel {
        InstalledModel {
            id: id.into(),
            kind: ModelKind::Speech,
            display_name: id.into(),
            model_version: "1".into(),
            source: if id == IMPORT { ModelSource::Imported } else { ModelSource::Curated },
            runtime: "whisper.cpp".into(),
            prompt_template: None,
            installed_at_unix: 1,
            verified_at_unix: None,
            manifest_sequence: None,
            files: vec![InstalledFile {
                install_name: id.into(),
                blob_sha256: id.into(),
                size_bytes: 5,
                source_name: id.into(),
            }],
            license_name: "MIT".into(),
            context_tokens: None,
            download_size_bytes: 5,
            source_url: None,
        }
    }

    const BOTH: [&str; 2] = [ENGLISH_TRANSLATION_MODEL_ID, LARGE_SPEECH_MODEL_ID];

    #[test]
    fn auto_uses_the_language_of_the_whole_recording_for_every_window() {
        let fake = Fake::new(
            "auto",
            &BOTH,
            LONG,
            "if [ $l = auto ]; then echo 'auto-detected language: kn' >&2; echo rough; else echo w$n; fi",
        );
        let output = fake.dictate(SpokenLanguage::Auto, SpeechTask::Transcribe);
        let runs = fake.runs();
        assert_eq!(runs[0], "whisper-small-q5_1 auto capture.wav ");
        assert!(runs.len() > 3 && runs[1..].iter().all(|run| run == "whisper-large-v3-q5_0 kn window "), "{runs:?}");
        let words: Vec<_> = (2..=runs.len()).map(|n| format!("w{n}")).collect();
        assert_eq!(output.text, words.join(" "));
        assert_eq!((output.detected_language.as_deref(), output.needs_review), (Some("kn"), None));
    }

    #[test]
    fn a_failed_window_keeps_the_others_and_asks_for_a_review() {
        let script = "if [ $m = whisper-large-v3-q5_0 ] && [ $n -gt 1 ]; then exit 1; fi; echo w$n";
        let fake = Fake::new("window", &BOTH, LONG, script);
        let output = fake.dictate(SpokenLanguage::Hi, SpeechTask::Transcribe);
        assert!(output.text.starts_with("w1 w3 w4"), "{}", output.text);
        assert_eq!((output.model_id.as_str(), output.needs_review.as_deref()), (BOTH[0], Some(FELL_BACK)));

        // Without another model, the rest of the recording is still transcribed.
        let fake = Fake::new("alone", &BOTH[1..], LONG, "if [ $n = 2 ]; then exit 1; fi; echo w$n");
        let output = fake.dictate(SpokenLanguage::Kn, SpeechTask::Transcribe);
        assert!(output.text.starts_with("w1 w3"), "{}", output.text);
        assert_eq!(output.needs_review.as_deref(), Some(INCOMPLETE));
        let json = serde_json::to_value(&output).unwrap();
        assert_eq!(json["reviewReason"], INCOMPLETE);
    }

    #[test]
    fn auto_does_not_hide_that_the_first_pass_lost_words() {
        let script = "if [ $l = auto ]; then echo 'auto-detected language: hi' >&2; echo first; else exit 1; fi";
        let fake = Fake::new("standard", &BOTH[..1], LONG, script);
        let output = fake.dictate(SpokenLanguage::Auto, SpeechTask::Transcribe);
        assert_eq!((output.text.as_str(), output.needs_review.as_deref()), ("first", Some(INCOMPLETE)));

        // The large model fails, and the standard one then transcribes the windows.
        let script = "case $m-$l in *large*) exit 1;; *auto) echo 'auto-detected language: hi' >&2; echo first;; *) echo w;; esac";
        let fake = Fake::new("large", &BOTH, LONG, script);
        let output = fake.dictate(SpokenLanguage::Auto, SpeechTask::Transcribe);
        assert!(output.text.starts_with("w w w"), "{}", output.text);
        assert_eq!(output.needs_review.as_deref(), Some(FELL_BACK));
    }

    #[test]
    fn a_fallback_model_that_cannot_translate_still_writes_the_words() {
        let script = "case $m in *large*) exit 1;; esac; echo words";
        for language in [SpokenLanguage::Hi, SpokenLanguage::Auto] {
            let fake = Fake::new("import", &[IMPORT, LARGE_SPEECH_MODEL_ID], 5, script);
            let output = fake.dictate(language, SpeechTask::TranslateToEnglish);
            assert_eq!((output.text.as_str(), output.task), ("words", SpeechTask::Transcribe));
            assert!(output.translation_error.unwrap().contains("cannot translate"));
            assert_eq!(output.needs_review.as_deref(), Some(FELL_BACK));
            assert!(fake.runs()[1].ends_with("capture.wav "), "the import must not get -tr: {:?}", fake.runs());
        }
    }

    #[test]
    fn a_full_disk_means_one_pass_and_a_review() {
        let fake = Fake::new("disk", &BOTH, LONG, "echo words");
        let audio = fake.paths.root.join("audio");
        std::fs::set_permissions(&audio, std::fs::Permissions::from_mode(0o500)).unwrap();
        let output = fake.dictate(SpokenLanguage::Kn, SpeechTask::Transcribe);
        std::fs::set_permissions(&audio, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!((output.text.as_str(), output.needs_review.as_deref()), ("words", Some(INCOMPLETE)));
        assert_eq!(fake.runs(), ["whisper-large-v3-q5_0 kn capture.wav "]);
    }

    #[test]
    fn a_text_that_was_cut_off_is_written_again_in_shorter_windows() {
        // More than 5 seconds of speech does not fit.
        let script = "if [ $(wc -c < \"$p\") -gt 160044 ]; then printf 'cut\\357\\277\\275\\n'; else echo w; fi";
        let fake = Fake::new("shorter", &BOTH, 7, script);
        let output = fake.dictate(SpokenLanguage::Kn, SpeechTask::Transcribe);
        assert_eq!((output.text.as_str(), output.needs_review), ("w w", None));
        let fake = Fake::new("many-shorter", &BOTH, LONG, script);
        let output = fake.dictate(SpokenLanguage::Kn, SpeechTask::Transcribe);
        assert!(output.text.split(' ').all(|word| word == "w"), "{}", output.text);
        assert_eq!(output.needs_review, None);

        // It never fits: keep what there is, without the mark.
        let fake = Fake::new("never", &BOTH, 5, "printf 'cut \\357\\277\\275\\n'");
        let output = fake.dictate(SpokenLanguage::Kn, SpeechTask::Transcribe);
        assert!(output.text.split(' ').all(|word| word == "cut"), "{}", output.text);
        assert_eq!(output.needs_review.as_deref(), Some(INCOMPLETE));
    }

    #[test]
    fn all_speech_passes_share_one_time_limit() {
        // The longest recording that the apps make.
        let fake = Fake::new("time", &BOTH, 120, "echo words");
        let (workers, wav) = (fake.workers(), fake.wav());
        let mut speech = Speech::new(&workers, &wav);
        let seconds = |duration: Duration| duration.as_secs_f64().round() as u64;
        assert_eq!(seconds(speech.deadline.saturating_duration_since(Instant::now())), 300);
        assert_eq!(seconds(speech.time_for(&installed(LARGE_SPEECH_MODEL_ID))), 240);
        speech.deadline -= Duration::from_secs(245);
        assert_eq!(seconds(speech.time_for(&installed(LARGE_SPEECH_MODEL_ID))), 0);
        assert_eq!(seconds(speech.time_for(&installed(ENGLISH_TRANSLATION_MODEL_ID))), 20, "limit of one pass");
        speech.deadline -= Duration::from_secs(60);
        assert!(matches!(
            speech.transcribe(&installed(ENGLISH_TRANSLATION_MODEL_ID), SpokenLanguage::Hi, SpokenLanguage::Hi, SpeechTask::Transcribe),
            Err(WorkerError::TimedOut)
        ));
    }
}
