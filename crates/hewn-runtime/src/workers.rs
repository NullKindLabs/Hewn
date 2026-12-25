//! Local inference worker supervision. Workers are short-lived child processes with cleared
//! environments, private stdin/stdout pipes, a wall-clock deadline and cooperative cancellation.
//! No model text ever leaves the machine.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// macOS ships `sandbox-exec`, a small exec-first wrapper that applies a Seatbelt profile to
/// itself and then execs the target. Spawning this wrapper avoids running `sandbox_init` in a
/// post-fork/pre-exec child of a multi-threaded parent (which could hang before our timeout loop
/// starts). The wrapper process is bounded by the same timeout/cancel kill as the worker itself.
#[cfg(target_os = "macos")]
pub const WORKER_SANDBOX_WRAPPER: &str = "/usr/bin/sandbox-exec";

/// Networking (including loopback, DNS and listening sockets) is denied for every inference
/// worker. The app itself keeps networking only for the explicit download service.
#[cfg(target_os = "macos")]
pub const WORKER_SANDBOX_PROFILE: &str = "(version 1)(allow default)(deny network*)";

use hewn_core::translate::{check_translation, TranslationPrompt, TRANSLATE_CONTEXT_TOKENS};
use hewn_core::rewrite::{clean_rewrite_output, format_chat_prompt, PromptTemplate, RewritePrompt};

use hewn_core::SpokenLanguage;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const WHISPER_BIN: &str = "whisper-cli";
/// llama.cpp's non-interactive completion binary. `llama-cli` is accepted as a fallback name.
pub const LLAMA_BIN: &str = "llama-completion";
pub const LLAMA_FALLBACK_BIN: &str = "llama-cli";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStatus {
    pub whisper_cli_path: Option<String>,
    pub llama_cli_path: Option<String>,
    pub whisper_available: bool,
    pub llama_available: bool,
}

pub(crate) fn is_executable(path: &Path) -> bool {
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

/// Development/CLI worker discovery: explicit env override, nearby bundle candidates, PATH and
/// common package-manager directories. **Never use this from the packaged desktop app** — the
/// desktop shell calls `discover_desktop_worker` / `desktop_worker_status`, which only accept
/// verified executables inside Afterquill's own packaged worker directory and ignore env/PATH.
pub fn discover_worker_for_dev(binary_name: &str) -> Option<PathBuf> {
    let env_key = match binary_name {
        WHISPER_BIN => Some("HEWN_WHISPER_CLI"),
        LLAMA_BIN | LLAMA_FALLBACK_BIN => Some("HEWN_LLAMA_CLI"),
        _ => None,
    };
    if let Some(key) = env_key {
        if let Some(value) = std::env::var_os(key) {
            let p = PathBuf::from(value);
            if is_executable(&p) {
                return Some(p);
            }
        }
    }
    let exe_name = if cfg!(windows) {
        format!("{binary_name}.exe")
    } else {
        binary_name.to_string()
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/usr/local/libexec"] {
        dirs.push(PathBuf::from(extra));
    }
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/bin"));
    }
    dirs.into_iter().map(|dir| dir.join(&exe_name)).find(|p| is_executable(p))
}

/// Backwards-compatible alias used by the CLI and verification harness.
pub fn discover_worker(binary_name: &str) -> Option<PathBuf> {
    discover_worker_for_dev(binary_name)
}

/// Locate the development llama.cpp completion worker (prefers `llama-completion`).
pub fn discover_llama() -> Option<PathBuf> {
    discover_worker(LLAMA_BIN).or_else(|| discover_worker(LLAMA_FALLBACK_BIN))
}

pub fn worker_status() -> WorkerStatus {
    let whisper = discover_worker(WHISPER_BIN);
    let llama = discover_llama();
    WorkerStatus {
        whisper_available: whisper.is_some(),
        llama_available: llama.is_some(),
        whisper_cli_path: whisper.map(|p| p.display().to_string()),
        llama_cli_path: llama.map(|p| p.display().to_string()),
    }
}

fn bundled_executable_name(binary_name: &str) -> String {
    if cfg!(windows) {
        format!("{binary_name}.exe")
    } else {
        binary_name.to_string()
    }
}

/// Resolve a worker inside the app's own packaged resources directory. Rejects symlinks,
/// non-regular files, group/other-writable files, empty files and anything whose canonical path
/// escapes the Resources root. `resources_root` is `Afterquill.app/Contents/Resources` on macOS.
pub fn bundled_worker_in_resources(resources_root: &Path, binary_name: &str) -> Option<PathBuf> {
    let canonical_root = std::fs::canonicalize(resources_root).ok()?;
    if !canonical_root.is_dir() {
        return None;
    }
    let exe_name = bundled_executable_name(binary_name);
    // Tauri copies the configured `resources/worker` directory under Resources/resources/worker.
    let candidates = [
        resources_root.join("resources").join("worker").join(&exe_name),
        resources_root.join("worker").join(&exe_name),
    ];
    for candidate in candidates {
        let Ok(link_meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
            continue;
        }
        if link_meta.len() == 0 {
            continue;
        }
        let Ok(canonical) = std::fs::canonicalize(&candidate) else {
            continue;
        };
        if !canonical.starts_with(&canonical_root) {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = link_meta.permissions().mode();
            if mode & 0o111 == 0 || mode & 0o022 != 0 {
                continue;
            }
        }
        return Some(canonical);
    }
    None
}

/// macOS app-bundle Resources root for the currently running executable
/// (`Afterquill.app/Contents/MacOS/<exe>` → `Afterquill.app/Contents/Resources`).
#[cfg(target_os = "macos")]
fn packaged_resources_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let macos_dir = exe.parent()?;
    let contents_dir = macos_dir.parent()?;
    Some(contents_dir.join("Resources"))
}

/// Locate a worker strictly inside Afterquill's packaged bundle. No environment variables, no PATH
/// lookup and no user-writable/untrusted locations are consulted.
pub fn discover_desktop_worker(binary_name: &str) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let root = packaged_resources_root()?;
        bundled_worker_in_resources(&root, binary_name)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = binary_name;
        None
    }
}

/// Packaged llama.cpp completion worker (`llama-completion`) inside Afterquill's bundle only.
pub fn discover_desktop_llama() -> Option<PathBuf> {
    discover_desktop_worker(LLAMA_BIN)
}

/// Worker status for the packaged desktop app, restricted to bundled executables.
pub fn desktop_worker_status() -> WorkerStatus {
    let whisper = discover_desktop_worker(WHISPER_BIN);
    let llama = discover_desktop_llama();
    WorkerStatus {
        whisper_available: whisper.is_some(),
        llama_available: llama.is_some(),
        whisper_cli_path: whisper.map(|p| p.display().to_string()),
        llama_cli_path: llama.map(|p| p.display().to_string()),
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum WorkerError {
    #[error("local worker {0} is not available on this machine")]
    NotAvailable(String),
    #[error("could not start local worker: {0}")]
    Spawn(String),
    #[error("local worker was not started because OS network isolation is unavailable: {0}")]
    Isolation(String),
    #[error("local worker timed out and was stopped")]
    TimedOut,
    #[error("local worker was cancelled")]
    Cancelled,
    #[error("local worker failed ({status}): {stderr}")]
    Failed { status: String, stderr: String },
    #[error("local worker temporary file error: {0}")]
    TempFile(String),
    #[error("local worker returned unusable output: {0}")]
    InvalidOutput(String),
}

#[derive(Debug, Clone)]
pub struct ProcessOutput {
    pub stdout: String,
    pub stderr: String,
    pub elapsed_ms: u128,
}

fn truncate_chars(s: &str, max: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max).collect();
        out.push('…');
        out
    }
}

/// Run a worker process with piped output, no inherited environment and a hard deadline.
/// On macOS the worker is launched through the OS `sandbox-exec` wrapper; elsewhere the runner
/// fails closed because no OS network-isolation adapter is available.
pub fn run_process(
    program: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ProcessOutput, WorkerError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(WorkerError::Cancelled);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (program, args, timeout, cancel);
        return Err(WorkerError::Isolation(
            "OS network isolation for inference workers is not implemented on this platform build, so the worker was not started. Nothing was sent anywhere.".into(),
        ));
    }
    #[cfg(target_os = "macos")]
    {
        run_process_via_wrapper(
            Path::new(WORKER_SANDBOX_WRAPPER),
            WORKER_SANDBOX_PROFILE,
            program,
            args,
            timeout,
            cancel,
        )
    }
}

/// Exec-first bounded launch: spawn `wrapper -p <profile> --? program args...` with no pre-exec
/// hook in this multi-threaded parent. All waiting happens after `spawn()` returns, so a slow,
/// hung or failing wrapper is killed by the normal deadline/cancel loop.
#[cfg(target_os = "macos")]
pub fn run_process_via_wrapper(
    wrapper: &Path,
    profile: &str,
    program: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ProcessOutput, WorkerError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(WorkerError::Cancelled);
    }
    let wrapper_meta = std::fs::symlink_metadata(wrapper).map_err(|e| {
        WorkerError::Isolation(format!(
            "OS sandbox wrapper {} is unavailable ({e}); refusing to start an unsandboxed inference worker",
            wrapper.display()
        ))
    })?;
    if wrapper_meta.file_type().is_symlink() || !wrapper_meta.file_type().is_file() {
        return Err(WorkerError::Isolation(format!(
            "OS sandbox wrapper {} is not a regular file; refusing to start an unsandboxed inference worker",
            wrapper.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if wrapper_meta.permissions().mode() & 0o111 == 0 {
            return Err(WorkerError::Isolation(format!(
                "OS sandbox wrapper {} is not executable; refusing to start an unsandboxed inference worker",
                wrapper.display()
            )));
        }
    }
    let started = Instant::now();
    let mut command = Command::new(wrapper);
    command
        .arg("-p")
        .arg(profile)
        .arg(program)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| {
        WorkerError::Isolation(format!(
            "could not start OS sandbox wrapper {} ({e}); the inference worker was not started",
            wrapper.display()
        ))
    })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = started + timeout;
    let mut killed_reason: Option<WorkerError> = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(WorkerError::Spawn(e.to_string()));
            }
        }
        if cancel.load(Ordering::SeqCst) {
            killed_reason = Some(WorkerError::Cancelled);
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        if Instant::now() >= deadline {
            killed_reason = Some(WorkerError::TimedOut);
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(8));
    };
    let out_bytes = stdout_thread.join().unwrap_or_default();
    let err_bytes = stderr_thread.join().unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis();
    if let Some(reason) = killed_reason {
        return Err(reason);
    }
    let stdout_text = String::from_utf8_lossy(&out_bytes).to_string();
    let stderr_text = String::from_utf8_lossy(&err_bytes).to_string();
    match status {
        Some(s) if s.success() => Ok(ProcessOutput {
            stdout: stdout_text,
            stderr: stderr_text,
            elapsed_ms,
        }),
        Some(s) => {
            // Some wrappers/workers print diagnostics to stdout; include a bounded tail.
            let detail = if stderr_text.trim().is_empty() {
                truncate_chars(&stdout_text, 400)
            } else {
                truncate_chars(&stderr_text, 400)
            };
            Err(WorkerError::Failed {
                status: s.to_string(),
                stderr: detail,
            })
        }
        None => Err(killed_reason.unwrap_or(WorkerError::Cancelled)),
    }
}

pub(crate) fn worker_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .saturating_sub(1)
        .clamp(2, 8) as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpeechTask {
    Transcribe,
    TranslateToEnglish,
}

impl Default for SpeechTask {
    fn default() -> Self {
        SpeechTask::Transcribe
    }
}

/// Numeric timing phases for one local speech transcription request. Contains no audio,
/// transcript text, target contents, app names or file paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionTimings {
    /// `"cli"` for the original whisper-cli process or `"helper"` for the optional warm helper.
    pub worker: String,
    /// True when the model was loaded for this request (CLI always; first helper request).
    pub cold_start: bool,
    pub queue_ms: u64,
    pub launch_ms: Option<u64>,
    pub model_load_ms: Option<u64>,
    pub inference_ms: Option<u64>,
    pub encode_ms: Option<u64>,
    pub decode_ms: Option<u64>,
    pub worker_ms: u64,
    /// True when the warm helper failed before delivery and this result came from the
    /// original whisper-cli fallback run.
    pub fallback_from_helper: bool,
}

impl TranscriptionTimings {
    pub fn cli(worker_ms: u64, fallback_from_helper: bool) -> Self {
        Self {
            worker: "cli".into(),
            cold_start: true,
            queue_ms: 0,
            launch_ms: None,
            model_load_ms: None,
            inference_ms: None,
            encode_ms: None,
            decode_ms: None,
            worker_ms,
            fallback_from_helper,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionOutput {
    pub text: String,
    /// Language label reported by the local recognizer when available (e.g. "en", "hi"). For
    /// Auto sessions this is propagated into render metadata; None routes to review.
    pub detected_language: Option<String>,
    pub elapsed_ms: u64,
    #[serde(default)]
    pub timings: TranscriptionTimings,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WhisperCliTimings {
    pub load_ms: Option<u64>,
    pub encode_ms: Option<u64>,
    pub decode_ms: Option<u64>,
    pub total_ms: Option<u64>,
}

/// Parse whisper.cpp's `whisper_print_timings` stderr lines so release-to-paste diagnostics can
/// separate model load from inference for the original CLI without changing its behavior.
pub fn parse_whisper_cli_timings(stderr: &str) -> WhisperCliTimings {
    let mut timings = WhisperCliTimings::default();
    for line in stderr.lines() {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("whisper_print_timings") {
            continue;
        }
        let Some(eq) = line.rfind('=') else { continue };
        let rhs = line[eq + 1..].trim();
        let Some(token) = rhs.split_whitespace().next() else { continue };
        let Ok(value) = token.parse::<f64>() else { continue };
        if !value.is_finite() || value < 0.0 {
            continue;
        }
        let ms = value.round() as u64;
        if lower.contains("load time") {
            timings.load_ms = Some(ms);
        } else if lower.contains("encode time") {
            timings.encode_ms = Some(ms);
        } else if lower.contains("decode time") {
            timings.decode_ms = Some(ms);
        } else if lower.contains("total time") {
            timings.total_ms = Some(ms);
        }
    }
    timings
}

fn cli_timings_from_output(output: &ProcessOutput, fallback_from_helper: bool) -> TranscriptionTimings {
    let parsed = parse_whisper_cli_timings(&output.stderr);
    let inference_ms = parsed
        .total_ms
        .map(|total| total.saturating_sub(parsed.load_ms.unwrap_or(0)));
    TranscriptionTimings {
        worker: "cli".into(),
        cold_start: true,
        queue_ms: 0,
        launch_ms: None,
        model_load_ms: parsed.load_ms,
        inference_ms,
        encode_ms: parsed.encode_ms,
        decode_ms: parsed.decode_ms,
        worker_ms: output.elapsed_ms.min(u64::MAX as u128) as u64,
        fallback_from_helper,
    }
}

/// Parse whisper.cpp's auto-detected language log line, e.g.
/// `whisper_full_with_state: auto-detected language: es (p = 0.98)`.
pub fn parse_detected_language(stderr: &str) -> Option<String> {
    const MARKER: &str = "auto-detected language:";
    for line in stderr.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(pos) = lower.find(MARKER) else {
            continue;
        };
        let rest = line[pos + MARKER.len()..].trim_start();
        let token = rest
            .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';'))
            .next()
            .unwrap_or("")
            .trim();
        if !token.is_empty()
            && token.len() <= 16
            && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Some(token.to_ascii_lowercase());
        }
    }
    None
}

pub(crate) fn clean_whisper_text(stdout: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw in stdout.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let normalized = line
            .trim_matches(|c| c == '[' || c == ']' || c == '(' || c == ')')
            .trim()
            .to_ascii_lowercase();
        if matches!(
            normalized.as_str(),
            "blank_audio" | "music" | "silence" | "inaudible" | "no speech" | "sound" | "blank audio"
        ) {
            continue;
        }
        lines.push(line.to_string());
    }
    // Join segments with single spaces; normalize internal whitespace runs.
    let joined = lines.join(" ");
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Build the whisper.cpp worker arguments for one captured speech task. `-l` always mirrors the
/// captured spoken-language snapshot (including `auto`); `-tr` is added only for explicit
/// `TranslateToEnglish` tasks.
pub fn whisper_args(
    model_path: &Path,
    wav_path: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
    threads: u32,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-m".into(),
        model_path.display().to_string(),
        "-f".into(),
        wav_path.display().to_string(),
        "-l".into(),
        language.to_whisper_code().to_string(),
        "-t".into(),
        threads.to_string(),
        "-nt".into(),
        // `-np` is intentionally not passed: whisper.cpp logs the auto-detected language on
        // stderr, which we propagate as metadata. Stdout remains plain transcript text.
    ];
    if task == SpeechTask::TranslateToEnglish {
        args.push("-tr".into());
    }
    args
}

/// Transcribe a 16 kHz mono 16-bit WAV file with whisper.cpp on CPU-only threads.
/// Translation is never enabled; the language hint is `auto` or a supported language code.
pub fn transcribe_wav(
    whisper_cli: &Path,
    model_path: &Path,
    wav_path: &Path,
    language: SpokenLanguage,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<TranscriptionOutput, WorkerError> {
    transcribe_wav_with_task(
        whisper_cli,
        model_path,
        wav_path,
        language,
        SpeechTask::Transcribe,
        timeout,
        cancel,
    )
}

/// Transcribe or explicitly translate a WAV file with whisper.cpp on CPU-only threads.
/// `SpeechTask::TranslateToEnglish` adds whisper.cpp's `-tr` flag; `Transcribe` never does.
pub fn transcribe_wav_with_task(
    whisper_cli: &Path,
    model_path: &Path,
    wav_path: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<TranscriptionOutput, WorkerError> {
    transcribe_wav_cli_with_task(
        whisper_cli,
        model_path,
        wav_path,
        language,
        task,
        timeout,
        cancel,
        false,
    )
}

/// Original whisper-cli path with an optional fallback marker for timing diagnostics.
pub(crate) fn transcribe_wav_cli_with_task(
    whisper_cli: &Path,
    model_path: &Path,
    wav_path: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
    timeout: Duration,
    cancel: &AtomicBool,
    fallback_from_helper: bool,
) -> Result<TranscriptionOutput, WorkerError> {
    if !is_executable(whisper_cli) {
        return Err(WorkerError::NotAvailable(format!(
            "{} ({})",
            WHISPER_BIN,
            whisper_cli.display()
        )));
    }
    let threads = worker_threads();
    let args = whisper_args(model_path, wav_path, language, task, threads);
    let output = run_process(whisper_cli, &args, timeout, cancel)?;
    let detected_language = parse_detected_language(&output.stderr);
    let text = clean_whisper_text(&output.stdout);
    if text.is_empty() {
        return Err(WorkerError::InvalidOutput(
            "no speech was recognized; nothing was inserted".into(),
        ));
    }
    let timings = cli_timings_from_output(&output, fallback_from_helper);
    Ok(TranscriptionOutput {
        text,
        detected_language,
        elapsed_ms: output.elapsed_ms as u64,
        timings,
    })
}

/// Run the optional local rewrite model, capped to the plan's 2,048-token context.
/// Returns cleaned plain text; validation happens in `hewn-core`.
pub fn rewrite_with_llama(
    llama_cli: &Path,
    model_path: &Path,
    prompt: &RewritePrompt,
    template: PromptTemplate,
    temp_dir: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, WorkerError> {
    let (text, stops) = format_chat_prompt(template, prompt);
    let request = LlamaRequest {
        prompt: &text,
        stops: &stops,
        max_output_tokens: prompt.max_output_tokens as usize,
        context_tokens: hewn_core::rewrite::REWRITE_CONTEXT_CAP_TOKENS,
        sampling: &["--temp", "0.2", "--top-p", "0.9", "--seed", "42"],
    };
    let cleaned = clean_rewrite_output(&run_llama(llama_cli, model_path, &request, temp_dir, timeout, cancel)?);
    if cleaned.is_empty() {
        return Err(WorkerError::InvalidOutput(
            "the local rewrite model returned no text".into(),
        ));
    }
    Ok(cleaned)
}

/// Translate text with the optional local translation model. The same text always gives the same
/// translation. Output that is empty, looping or in the wrong script is an error.
pub fn translate_with_llama(
    llama_cli: &Path,
    model_path: &Path,
    prompt: &TranslationPrompt,
    target: SpokenLanguage,
    temp_dir: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, WorkerError> {
    let request = LlamaRequest {
        prompt: &prompt.text,
        stops: &prompt.stops,
        max_output_tokens: prompt.max_output_tokens,
        context_tokens: TRANSLATE_CONTEXT_TOKENS,
        sampling: &["--temp", "0"],
    };
    let raw = run_llama(llama_cli, model_path, &request, temp_dir, timeout, cancel)?;
    check_translation(&raw, target).map_err(|e| WorkerError::InvalidOutput(e.to_string()))
}

struct LlamaRequest<'a> {
    prompt: &'a str,
    stops: &'a [String],
    max_output_tokens: usize,
    context_tokens: usize,
    sampling: &'a [&'a str],
}

/// Run llama.cpp CPU-only. The formatted prompt is written to a 0600 temporary file (removed on
/// drop) and passed with `-f`, so transcript text never appears in process argv / `ps` output.
fn run_llama(
    llama_cli: &Path,
    model_path: &Path,
    request: &LlamaRequest,
    temp_dir: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, WorkerError> {
    if !is_executable(llama_cli) {
        return Err(WorkerError::NotAvailable(format!(
            "{} ({})",
            LLAMA_BIN,
            llama_cli.display()
        )));
    }
    // The RAII guard deletes the prompt on success, error, timeout and cancellation.
    let (prompt_guard, prompt_path) =
        crate::temp::write_private(temp_dir, "prompt", Some("txt"), request.prompt.as_bytes())
            .map_err(|e| WorkerError::TempFile(format!("cannot write private prompt: {e}")))?;
    let mut args: Vec<String> = vec![
        "-m".into(),
        model_path.display().to_string(),
        "-f".into(),
        prompt_path.display().to_string(),
        "-n".into(),
        request.max_output_tokens.to_string(),
        "-c".into(),
        request.context_tokens.to_string(),
    ];
    args.extend(request.sampling.iter().map(|s| s.to_string()));
    args.extend(["-t".into(), worker_threads().to_string()]);
    args.extend(
        ["-ngl", "0", "--offline", "--no-display-prompt", "--simple-io", "--no-warmup", "-no-cnv"]
            .map(String::from),
    );
    for stop in request.stops {
        args.extend(["-r".into(), stop.clone()]);
    }
    let output = run_process(llama_cli, &args, timeout, cancel);
    drop(prompt_guard);
    Ok(output?.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn whisper_text_cleanup_drops_blank_markers_and_normalizes_space() {
        assert_eq!(
            clean_whisper_text("  [BLANK_AUDIO]\n Hello   there.\nSecond line\n(music)\n"),
            "Hello there. Second line"
        );
        assert_eq!(clean_whisper_text("[BLANK_AUDIO]\n (silence) "), "");
        assert_eq!(clean_whisper_text("नमस्ते दोस्त"), "नमस्ते दोस्त");
    }

    #[test]
    fn detected_language_parser_reads_whisper_logs_only() {
        assert_eq!(
            parse_detected_language("whisper_full_with_state: auto-detected language: es (p = 0.98)\n"),
            Some("es".into())
        );
        assert_eq!(
            parse_detected_language("junk\nauto-detected language: HI-IN (p = 0.51)\n"),
            Some("hi-in".into())
        );
        assert_eq!(parse_detected_language("read_audio_data: reading audio data\n"), None);
        assert_eq!(parse_detected_language("auto-detected language: (p = 0.1)"), None);
        assert_eq!(parse_detected_language("auto-detected language: <script>"), None);
    }

    fn whisper_lang_for(args: &[String]) -> Option<&str> {
        args.windows(2)
            .find(|pair| pair[0] == "-l")
            .map(|pair| pair[1].as_str())
    }

    #[test]
    fn whisper_args_keep_language_snapshot_and_only_add_tr_for_translation() {
        let model = Path::new("/tmp/model.bin");
        let wav = Path::new("/tmp/capture.wav");

        let auto = whisper_args(model, wav, SpokenLanguage::Auto, SpeechTask::Transcribe, 4);
        assert_eq!(whisper_lang_for(&auto), Some("auto"));
        assert_eq!(auto.iter().filter(|a| a.as_str() == "-tr").count(), 0, "{auto:?}");
        assert!(auto.iter().any(|a| a == "-nt"));

        let fr = whisper_args(model, wav, SpokenLanguage::Fr, SpeechTask::Transcribe, 4);
        assert_eq!(whisper_lang_for(&fr), Some("fr"));
        assert_eq!(fr.iter().filter(|a| a.as_str() == "-tr").count(), 0, "{fr:?}");

        let translated = whisper_args(model, wav, SpokenLanguage::Fr, SpeechTask::TranslateToEnglish, 4);
        assert_eq!(whisper_lang_for(&translated), Some("fr"));
        assert_eq!(translated.iter().filter(|a| a.as_str() == "-tr").count(), 1, "{translated:?}");

        let auto_translated = whisper_args(model, wav, SpokenLanguage::Auto, SpeechTask::TranslateToEnglish, 4);
        assert_eq!(whisper_lang_for(&auto_translated), Some("auto"));
        assert_eq!(auto_translated.iter().filter(|a| a.as_str() == "-tr").count(), 1);

        for language in SpokenLanguage::ALL {
            for (task, tr) in [(SpeechTask::Transcribe, 0), (SpeechTask::TranslateToEnglish, 1)] {
                let args = whisper_args(model, wav, language, task, 4);
                assert_eq!(whisper_lang_for(&args), Some(language.code()));
                assert_eq!(args.iter().filter(|a| a.as_str() == "-tr").count(), tr, "{args:?}");
            }
        }
    }

    #[test]
    fn whisper_cli_timings_parse_load_inference_and_serialize_numeric_only() {
        let stderr = "\
whisper_print_timings:        load time =    123.45 ms
whisper_print_timings:      sample time =      1.20 ms /     1 runs
whisper_print_timings:        mel time =      2.00 ms
whisper_print_timings:     encode time =     50.00 ms /     1 runs
whisper_print_timings:     decode time =    120.00 ms /    20 runs
whisper_print_timings:       total time =    310.00 ms
";
        let parsed = parse_whisper_cli_timings(stderr);
        assert_eq!(parsed.load_ms, Some(123));
        assert_eq!(parsed.encode_ms, Some(50));
        assert_eq!(parsed.decode_ms, Some(120));
        assert_eq!(parsed.total_ms, Some(310));
        let timings = TranscriptionTimings {
            worker: "cli".into(),
            cold_start: true,
            queue_ms: 0,
            launch_ms: None,
            model_load_ms: parsed.load_ms,
            inference_ms: parsed.total_ms.map(|t| t.saturating_sub(parsed.load_ms.unwrap_or(0))),
            encode_ms: parsed.encode_ms,
            decode_ms: parsed.decode_ms,
            worker_ms: 500,
            fallback_from_helper: false,
        };
        assert_eq!(timings.inference_ms, Some(187));
        let json = serde_json::to_string(&timings).unwrap();
        for key in ["\"worker\":\"cli\"", "\"coldStart\":true", "\"modelLoadMs\":123", "\"inferenceMs\":187", "\"fallbackFromHelper\":false"] {
            assert!(json.contains(key), "missing {key} in {json}");
        }
        assert!(!json.contains("/tmp"), "{json}");
        // Missing or malformed lines leave fields unknown rather than inventing numbers.
        assert_eq!(parse_whisper_cli_timings("no timings here\nload time = nope ms\n"), WhisperCliTimings::default());
    }

    #[test]
    fn speech_task_serializes_camel_case() {
        assert_eq!(serde_json::to_string(&SpeechTask::Transcribe).unwrap(), "\"transcribe\"");
        assert_eq!(
            serde_json::to_string(&SpeechTask::TranslateToEnglish).unwrap(),
            "\"translateToEnglish\""
        );
        assert_eq!(
            serde_json::from_str::<SpeechTask>("\"translateToEnglish\"").unwrap(),
            SpeechTask::TranslateToEnglish
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn process_runner_enforces_deadline_and_cancel() {
        let program = PathBuf::from("/bin/sleep");
        let args = vec!["2".to_string()];
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        let err = run_process(&program, &args, Duration::from_millis(80), &cancel).unwrap_err();
        assert_eq!(err, WorkerError::TimedOut);
        assert!(start.elapsed() < Duration::from_millis(1200));

        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let handle = std::thread::spawn(move || {
            run_process(&PathBuf::from("/bin/sleep"), &["2".to_string()], Duration::from_secs(5), &c2)
        });
        std::thread::sleep(Duration::from_millis(60));
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(handle.join().unwrap().unwrap_err(), WorkerError::Cancelled);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn process_runner_captures_output_and_clears_environment() {
        // /usr/bin/env prints the cleared environment; PATH is the only variable.
        let out = run_process(&PathBuf::from("/usr/bin/env"), &[], Duration::from_secs(2), &AtomicBool::new(false)).unwrap();
        assert!(out.stdout.contains("PATH=/usr/bin:/bin"));
        assert!(!out.stdout.contains("HOME="));
        assert!(!out.stdout.to_ascii_uppercase().contains("PROXY="));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn missing_binary_reports_not_available_and_bad_exit_reports_failure() {
        let err = transcribe_wav(
            Path::new("/nonexistent/whisper-cli"),
            Path::new("/tmp/model.bin"),
            Path::new("/tmp/a.wav"),
            SpokenLanguage::Auto,
            Duration::from_secs(1),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(matches!(err, WorkerError::NotAvailable(_)));

        let out = run_process(&PathBuf::from("/bin/sh"), &["-c".into(), "echo boom >&2; exit 3".into()], Duration::from_secs(2), &AtomicBool::new(false)).unwrap_err();
        match out {
            WorkerError::Failed { stderr, .. } => assert!(stderr.contains("boom")),
            other => panic!("unexpected {other:?}"),
        }
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hewn-worker-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn desktop_worker_resolution_accepts_only_trusted_bundled_executables() {
        use std::os::unix::fs::PermissionsExt;
        let root = test_dir("bundled");
        let resources = root.join("Resources");
        let worker_dir = resources.join("resources").join("worker");
        std::fs::create_dir_all(&worker_dir).unwrap();
        let worker = worker_dir.join("whisper-cli");
        std::fs::write(&worker, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(bundled_worker_in_resources(&resources, WHISPER_BIN), Some(std::fs::canonicalize(&worker).unwrap()));

        // Non-executable and group/other-writable files are rejected.
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(bundled_worker_in_resources(&resources, WHISPER_BIN), None);
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o775)).unwrap();
        assert_eq!(bundled_worker_in_resources(&resources, WHISPER_BIN), None);

        // A symlink to an executable outside the resources root is rejected.
        std::fs::remove_file(&worker).unwrap();
        let outside = root.join("outside-whisper");
        std::fs::write(&outside, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&outside, &worker).unwrap();
        assert_eq!(bundled_worker_in_resources(&resources, WHISPER_BIN), None);

        // Environment overrides and PATH are ignored by desktop discovery: the test executable
        // is not inside Afterquill.app, so even a valid HEWN_WHISPER_CLI executable resolves to None.
        let fake = root.join("fake-whisper-cli");
        std::fs::write(&fake, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("HEWN_WHISPER_CLI", &fake);
        assert_eq!(discover_desktop_worker(WHISPER_BIN), None);
        std::env::remove_var("HEWN_WHISPER_CLI");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires HEWN_TEST_LLAMA (static llama-completion) and HEWN_TEST_MODEL (GGUF path)"]
    fn live_rewrite_uses_private_prompt_file_with_static_worker() {
        let llama = std::env::var("HEWN_TEST_LLAMA").expect("HEWN_TEST_LLAMA");
        let model = std::env::var("HEWN_TEST_MODEL").expect("HEWN_TEST_MODEL");
        let temp_dir = std::env::temp_dir().join(format!("hewn-live-rewrite-{}", std::process::id()));
        let prompt = RewritePrompt {
            system: "Rewrite the transcript into clear written text. Preserve names, numbers, identifiers, URLs exactly. Output only the rewritten text.".into(),
            user: "HEWNCANARY7Q2 please send the release notes to alex tomorrow at 10 30 and remind priya about PR_42".into(),
            max_output_tokens: 96,
            estimated_tokens: 120,
        };
        let out = rewrite_with_llama(
            Path::new(&llama),
            Path::new(&model),
            &prompt,
            PromptTemplate::ChatMl,
            &temp_dir,
            Duration::from_secs(20),
            &AtomicBool::new(false),
        )
        .expect("static llama worker rewrite");
        assert!(!out.trim().is_empty());
        assert!(!out.contains("<|im_end|>"));
        let leftovers: Vec<String> = std::fs::read_dir(&temp_dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| n.starts_with("prompt-"))
                    .collect()
            })
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "prompt temp files must be deleted: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rewrite_prompt_is_passed_via_private_file_not_argv_and_deleted() {
        use std::os::unix::fs::PermissionsExt;
        let dir = test_dir("prompt-file");
        let args_log = dir.join("args.log");
        let mode_log = dir.join("mode.log");
        let script = dir.join("fake-llama-completion");
        let script_body = format!(
            "#!/bin/sh\nlog='{}'\nmode='{}'\n: > \"$log\"\nprev=''\nfor a in \"$@\"; do\n  printf '%s\\n' \"$a\" >> \"$log\"\n  if [ \"$prev\" = \"-f\" ]; then stat -f '%Lp' \"$a\" > \"$mode\"; fi\n  prev=\"$a\"\ndone\nprintf '\\nRewritten output. [end of text]\\n'\n",
            args_log.display(),
            mode_log.display()
        );
        std::fs::write(&script, script_body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let prompt = RewritePrompt {
            system: "SYSTEM PROMPT".into(),
            user: "secret transcript text 4242".into(),
            max_output_tokens: 96,
            estimated_tokens: 100,
        };
        let temp_dir = dir.join("tmp");
        let out = rewrite_with_llama(
            &script,
            Path::new("/tmp/fake-model.gguf"),
            &prompt,
            PromptTemplate::ChatMl,
            &temp_dir,
            Duration::from_secs(5),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(out, "Rewritten output.");

        let args = std::fs::read_to_string(&args_log).unwrap();
        let lines: Vec<&str> = args.lines().collect();
        assert!(lines.contains(&"-f"), "worker must receive -f prompt file: {lines:?}");
        assert!(!args.contains("secret transcript text 4242"), "prompt must never appear in argv");
        assert!(!args.contains("SYSTEM PROMPT"), "system prompt must never appear in argv");
        assert!(!args.contains("chatml") && !args.contains("<|im_start|>"), "formatted prompt leaked into argv: {args}");
        let f_index = lines.iter().position(|l| *l == "-f").unwrap();
        let prompt_path = PathBuf::from(lines[f_index + 1]);
        assert!(prompt_path.starts_with(&temp_dir));
        assert!(!prompt_path.exists(), "temporary prompt file must be deleted after the worker exits");
        assert_eq!(std::fs::read_to_string(&mode_log).unwrap().trim(), "600");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn worker_processes_are_denied_network_by_os_sandbox_while_controls_work() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_server = stop.clone();
        let server = std::thread::spawn(move || {
            let mut served = 0usize;
            while !stop_server.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buf = [0u8; 512];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
                        let _ = stream.flush();
                        served += 1;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            served
        });
        let url = format!("http://{addr}/");

        // Control: an unsandboxed process can reach the loopback fixture server, proving the
        // server works and that the denial below is caused by the worker sandbox.
        let control = std::process::Command::new("/usr/bin/curl")
            .args(["-sS", "--max-time", "3", &url])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("run control curl");
        assert!(control.status.success(), "control curl failed: {control:?}");
        assert_eq!(String::from_utf8_lossy(&control.stdout), "ok");

        // Same command through run_process (worker supervisor): OS sandbox denies networking.
        let denied = run_process(
            Path::new("/usr/bin/curl"),
            &["-sS".into(), "--max-time".into(), "3".into(), url.clone()],
            Duration::from_secs(6),
            &AtomicBool::new(false),
        );
        assert!(denied.is_err(), "sandboxed worker must not reach the network: {denied:?}");
        match denied {
            Err(WorkerError::Failed { .. }) => {}
            other => panic!("expected curl failure from OS network denial, got {other:?}"),
        }

        // Even a shell trying to reach the fixture server through run_process is denied.
        let shell = run_process(
            Path::new("/bin/sh"),
            &["-c".into(), format!("/usr/bin/curl -sS --max-time 3 {url}")],
            Duration::from_secs(6),
            &AtomicBool::new(false),
        );
        assert!(matches!(shell, Err(WorkerError::Failed { .. })), "shell inside worker sandbox must be denied: {shell:?}");

        stop.store(true, Ordering::SeqCst);
        let served = server.join().unwrap_or(0);
        assert_eq!(served, 1, "only the unsandboxed control request may reach the server");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn sandbox_wrapper_failures_fail_closed_and_hanging_wrappers_are_bounded() {
        use std::os::unix::fs::PermissionsExt;
        let dir = test_dir("wrapper-failure");
        let no_args: Vec<String> = Vec::new();
        let cancel = AtomicBool::new(false);
        let true_bin = Path::new("/usr/bin/true");

        // Missing / non-executable / symlink wrapper: refuse to start an unsandboxed worker.
        let missing = dir.join("missing-sandbox");
        let err = run_process_via_wrapper(&missing, WORKER_SANDBOX_PROFILE, true_bin, &no_args, Duration::from_secs(1), &cancel).unwrap_err();
        assert!(matches!(err, WorkerError::Isolation(_)), "missing wrapper: {err:?}");

        let non_exec = dir.join("non-exec-wrapper");
        std::fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = run_process_via_wrapper(&non_exec, WORKER_SANDBOX_PROFILE, true_bin, &no_args, Duration::from_secs(1), &cancel).unwrap_err();
        assert!(matches!(err, WorkerError::Isolation(_)), "non-executable wrapper: {err:?}");

        // A wrapper that rejects/fails returns Failed with stderr (never Ok / never unsandboxed).
        let failing = dir.join("failing-wrapper");
        std::fs::write(&failing, "#!/bin/sh\necho 'sandbox setup denied' >&2\nexit 71\n").unwrap();
        std::fs::set_permissions(&failing, std::fs::Permissions::from_mode(0o755)).unwrap();
        match run_process_via_wrapper(&failing, WORKER_SANDBOX_PROFILE, true_bin, &no_args, Duration::from_secs(2), &cancel).unwrap_err() {
            WorkerError::Failed { status, stderr } => {
                assert!(status.contains("71") || status.contains("exit status"), "status: {status}");
                assert!(stderr.contains("sandbox setup denied"), "stderr: {stderr}");
            }
            other => panic!("expected Failed from failing wrapper, got {other:?}"),
        }

        // A wrapper that hangs before exec is bounded by the normal timeout loop (no pre-exec
        // hook can block spawn in this multi-threaded parent).
        let hanging = dir.join("hanging-wrapper");
        std::fs::write(&hanging, "#!/bin/sh\nexec /bin/sleep 5\n").unwrap();
        std::fs::set_permissions(&hanging, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let err = run_process_via_wrapper(&hanging, WORKER_SANDBOX_PROFILE, true_bin, &no_args, Duration::from_millis(120), &cancel).unwrap_err();
        assert_eq!(err, WorkerError::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2), "hanging wrapper was not bounded: {:?}", start.elapsed());

        // Real wrapper with a missing program fails closed instead of reporting success.
        let err = run_process_via_wrapper(
            Path::new(WORKER_SANDBOX_WRAPPER),
            WORKER_SANDBOX_PROFILE,
            &dir.join("no-such-worker-program"),
            &no_args,
            Duration::from_secs(2),
            &cancel,
        )
        .unwrap_err();
        assert!(matches!(err, WorkerError::Failed { .. }), "missing program through real wrapper: {err:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

}
