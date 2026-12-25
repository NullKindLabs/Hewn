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

/// Linux uses bubblewrap (`bwrap`) with `--unshare-net` to place every inference worker inside a
/// kernel-enforced empty network namespace with minimal read-only binds.
#[cfg(all(unix, not(target_os = "macos")))]
pub const LINUX_BWRAP_CANDIDATES: &[&str] = &["/usr/bin/bwrap", "/bin/bwrap"];

/// Describe the active OS network-isolation backend compiled/available on this machine.
pub fn sandbox_backend_name() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        if validate_unix_wrapper(Path::new(WORKER_SANDBOX_WRAPPER), false).is_ok() {
            "seatbelt"
        } else {
            "unavailable"
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if find_linux_bwrap().is_ok() {
            "bubblewrap"
        } else {
            "unavailable"
        }
    }
    #[cfg(target_os = "windows")]
    {
        "appcontainer"
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        "unavailable"
    }
}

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

/// Packaged resources root for the currently running executable:
/// - macOS: `Afterquill.app/Contents/MacOS/<exe>` → `Afterquill.app/Contents/Resources`
/// - Windows: `<install_dir>\<exe>.exe` → `<install_dir>`
/// - Linux: `/usr/bin/<exe>` or AppImage `usr/bin/<exe>` → `../lib/Afterquill`, `../lib/afterquill`,
///   `../share/afterquill`, or `<exe_dir>` (no environment variables like `APPDIR` are trusted).
fn packaged_resources_roots() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    let Some(exe_dir) = exe.parent() else {
        return Vec::new();
    };
    #[cfg(target_os = "macos")]
    {
        match exe_dir.parent() {
            Some(contents_dir) => vec![contents_dir.join("Resources")],
            None => Vec::new(),
        }
    }
    #[cfg(target_os = "windows")]
    {
        vec![exe_dir.to_path_buf()]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut roots = Vec::new();
        if let Some(prefix) = exe_dir.parent() {
            roots.push(prefix.join("lib").join("Afterquill"));
            roots.push(prefix.join("lib").join("afterquill"));
            roots.push(prefix.join("lib").join("hewn-desktop"));
            roots.push(prefix.join("share").join("afterquill"));
        }
        roots.push(exe_dir.to_path_buf());
        roots
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        Vec::new()
    }
}

/// Locate a worker strictly inside Afterquill's packaged bundle. No environment variables, no PATH
/// lookup and no user-writable/untrusted locations are consulted.
pub fn discover_desktop_worker(binary_name: &str) -> Option<PathBuf> {
    for root in packaged_resources_roots() {
        if let Some(path) = bundled_worker_in_resources(&root, binary_name) {
            return Some(path);
        }
    }
    None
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
    #[error("no speech was recognized; nothing was inserted")]
    NoSpeech,
}

impl WorkerError {
    /// The reason in words for the user, without the internal prefix.
    pub fn reason(&self) -> String {
        match self {
            WorkerError::InvalidOutput(reason) => reason.clone(),
            other => other.to_string(),
        }
    }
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
/// On macOS the worker runs under `/usr/bin/sandbox-exec`, on Linux under `/usr/bin/bwrap
/// --unshare-net` (least-privilege read-only binds), and on Windows inside a zero-capability
/// AppContainer + Job Object. Any missing/failed sandbox fails closed with `WorkerError::Isolation`.
pub fn run_process(
    program: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ProcessOutput, WorkerError> {
    run_process_with_read_paths(program, args, &[], timeout, cancel)
}

/// Same as `run_process`, also granting the OS sandbox read-only access to the listed files or
/// directories (model weights, private temp WAV/prompt files).
pub fn run_process_with_read_paths(
    program: &Path,
    args: &[String],
    read_paths: &[&Path],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ProcessOutput, WorkerError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(WorkerError::Cancelled);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = read_paths;
        let prefix = ["-p".to_string(), WORKER_SANDBOX_PROFILE.to_string()];
        run_process_via_wrapper_args(
            Path::new(WORKER_SANDBOX_WRAPPER),
            &prefix,
            program,
            args,
            timeout,
            cancel,
            false,
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let wrapper = find_linux_bwrap()?;
        let prefix = build_linux_bwrap_args(program, read_paths);
        run_process_via_wrapper_args(&wrapper, &prefix, program, args, timeout, cancel, true)
    }
    #[cfg(target_os = "windows")]
    {
        crate::windows_sandbox::run_sandboxed(program, args, read_paths, timeout, cancel)
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = (program, args, read_paths, timeout, cancel);
        Err(WorkerError::Isolation(
            "OS network isolation for inference workers is not implemented on this platform build, so the worker was not started. Nothing was sent anywhere.".into(),
        ))
    }
}

#[cfg(unix)]
pub(crate) fn validate_unix_wrapper(wrapper: &Path, require_root_owned: bool) -> Result<(), WorkerError> {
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
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mode = wrapper_meta.permissions().mode();
    if mode & 0o111 == 0 {
        return Err(WorkerError::Isolation(format!(
            "OS sandbox wrapper {} is not executable; refusing to start an unsandboxed inference worker",
            wrapper.display()
        )));
    }
    if require_root_owned && (wrapper_meta.uid() != 0 || mode & 0o022 != 0) {
        return Err(WorkerError::Isolation(format!(
            "OS sandbox wrapper {} is not root-owned and protected from writes; refusing to start an unsandboxed inference worker",
            wrapper.display()
        )));
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn find_linux_bwrap() -> Result<PathBuf, WorkerError> {
    let mut last_err = None;
    for candidate in LINUX_BWRAP_CANDIDATES {
        let p = Path::new(candidate);
        match validate_unix_wrapper(p, true) {
            Ok(()) => return Ok(p.to_path_buf()),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        WorkerError::Isolation(
            "bubblewrap (bwrap) is not installed; install the bubblewrap package to run local inference safely inside a network-isolated sandbox.".into(),
        )
    }))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn is_covered_by_system_ro_bind(path: &Path) -> bool {
    for prefix in ["/usr/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/lib32/"] {
        if path.starts_with(prefix) {
            return true;
        }
    }
    false
}

/// Build least-privilege bubblewrap arguments for Linux worker isolation:
/// - `--unshare-net` creates an empty network namespace (no loopback, external network, DNS, or
///   listening sockets).
/// - `--die-with-parent` guarantees workers cannot survive if the app exits unexpectedly.
/// - Only standard runtime libraries, the worker binary, and explicit input paths are bound
///   read-only; `/etc/resolv.conf`, `/etc/hosts`, `/run`, `/var`, and `$HOME` are not exposed.
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn build_linux_bwrap_args(program: &Path, read_paths: &[&Path]) -> Vec<String> {
    let mut args = vec![
        "--unshare-net".to_string(),
        "--unshare-pid".to_string(),
        "--unshare-ipc".to_string(),
        "--unshare-uts".to_string(),
        "--die-with-parent".to_string(),
        "--new-session".to_string(),
        "--ro-bind".to_string(),
        "/usr".to_string(),
        "/usr".to_string(),
    ];
    for sys_path in ["/lib", "/lib64", "/lib32", "/bin", "/sbin"] {
        let p = Path::new(sys_path);
        if let Ok(meta) = std::fs::symlink_metadata(p) {
            if meta.file_type().is_symlink() {
                if let Ok(target) = std::fs::read_link(p) {
                    args.push("--symlink".into());
                    args.push(target.to_string_lossy().to_string());
                    args.push(sys_path.into());
                }
            } else if meta.file_type().is_dir() {
                args.push("--ro-bind".into());
                args.push(sys_path.into());
                args.push(sys_path.into());
            }
        }
    }
    if Path::new("/etc/ld.so.cache").is_file() {
        args.push("--ro-bind".into());
        args.push("/etc/ld.so.cache".into());
        args.push("/etc/ld.so.cache".into());
    }
    args.extend([
        "--proc".into(),
        "/proc".into(),
        "--dev".into(),
        "/dev".into(),
        "--tmpfs".into(),
        "/tmp".into(),
    ]);

    let mut bound: Vec<PathBuf> = Vec::new();
    let mut add_ro_bind = |p: &Path| {
        let resolved = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if !resolved.exists() || is_covered_by_system_ro_bind(&resolved) {
            return;
        }
        if bound.iter().any(|existing| existing == &resolved || resolved.starts_with(existing)) {
            return;
        }
        let s = resolved.to_string_lossy().to_string();
        args.push("--ro-bind".into());
        args.push(s.clone());
        args.push(s);
        // Also bind the original non-canonical path if different (e.g. symlinked temp dir),
        // skipping when the parent is a symlink inside a system dir.
        if p != resolved && !is_covered_by_system_ro_bind(p) && p.exists() {
            let orig = p.to_string_lossy().to_string();
            if !bound.iter().any(|existing| existing == p) {
                args.push("--ro-bind".into());
                args.push(resolved.to_string_lossy().to_string());
                args.push(orig);
                bound.push(p.to_path_buf());
            }
        }
        bound.push(resolved);
    };

    add_ro_bind(program);
    for p in read_paths {
        add_ro_bind(p);
    }
    args.push("--".into());
    args
}

/// Exec-first bounded launch: spawn `wrapper -p <profile> program args...` with no pre-exec
/// hook in this multi-threaded parent.
#[cfg(target_os = "macos")]
pub fn run_process_via_wrapper(
    wrapper: &Path,
    profile: &str,
    program: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ProcessOutput, WorkerError> {
    let prefix = ["-p".to_string(), profile.to_string()];
    run_process_via_wrapper_args(wrapper, &prefix, program, args, timeout, cancel, false)
}

#[cfg(unix)]
pub fn run_process_via_wrapper_args(
    wrapper: &Path,
    wrapper_args: &[String],
    program: &Path,
    args: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
    require_root_owned: bool,
) -> Result<ProcessOutput, WorkerError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(WorkerError::Cancelled);
    }
    validate_unix_wrapper(wrapper, require_root_owned)?;
    let started = Instant::now();
    let mut command = Command::new(wrapper);
    command
        .args(wrapper_args)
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
    if language.fills_speech_windows() {
        // The same as in hewn-whisper-helper.cpp: Whisper takes normal text for a repetition loop.
        args.extend(["-et".into(), "1.8".into()]);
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
    let output = run_process_with_read_paths(whisper_cli, &args, &[model_path, wav_path], timeout, cancel)?;
    let detected_language = parse_detected_language(&output.stderr);
    let text = clean_whisper_text(&output.stdout);
    if text.is_empty() {
        return Err(WorkerError::NoSpeech);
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
/// `--no-escape` keeps a typed `C:\new` as it is, and stops `\x3c` from becoming a control marker.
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
        ["-ngl", "0", "--offline", "--no-escape", "--no-display-prompt", "--simple-io", "--no-warmup", "-no-cnv"]
            .map(String::from),
    );
    for stop in request.stops {
        args.extend(["-r".into(), stop.clone()]);
    }
    let output = run_process_with_read_paths(llama_cli, &args, &[model_path, prompt_path.as_path()], timeout, cancel);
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

        assert!(!fr.contains(&"-et".into()));
        assert!(whisper_args(model, wav, SpokenLanguage::Kn, SpeechTask::Transcribe, 4).ends_with(&["-et".into(), "1.8".into()]));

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
        // Generous, because macOS checks each new script, one at a time, before it runs.
        match run_process_via_wrapper(&failing, WORKER_SANDBOX_PROFILE, true_bin, &no_args, Duration::from_secs(20), &cancel).unwrap_err() {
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
            Duration::from_secs(20),
            &cancel,
        )
        .unwrap_err();
        assert!(matches!(err, WorkerError::Failed { .. }), "missing program through real wrapper: {err:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_bwrap_denies_network_clears_env_and_enforces_deadline_and_cancel() {
        use std::io::Write;
        use std::net::TcpListener;

        if find_linux_bwrap().is_err() {
            // Skip only if bubblewrap is genuinely absent; runtime itself still fails closed.
            return;
        }

        // 1. Cleared environment (no HOME, no HTTP_PROXY/HTTPS_PROXY).
        std::env::set_var("HEWN_SECRET_PROBE", "do-not-leak");
        let env_out = run_process(
            Path::new("/usr/bin/env"),
            &[],
            Duration::from_secs(3),
            &AtomicBool::new(false),
        )
        .expect("bwrap env");
        std::env::remove_var("HEWN_SECRET_PROBE");
        assert!(env_out.stdout.contains("PATH=/usr/bin:/bin"), "{}", env_out.stdout);
        assert!(!env_out.stdout.contains("HEWN_SECRET_PROBE"), "{}", env_out.stdout);
        assert!(!env_out.stdout.contains("HOME="), "{}", env_out.stdout);

        // 2. Kernel network namespace isolation blocks loopback while unsandboxed control connects.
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
                        let _ = stream.write_all(b"ok");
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
        let py_probe = format!(
            "import socket; c=socket.create_connection(('127.0.0.1', {}), 2); print(c.recv(16).decode()); c.close()",
            addr.port()
        );
        let control = std::process::Command::new("/usr/bin/python3")
            .args(["-c", &py_probe])
            .output()
            .expect("control python3");
        assert!(control.status.success(), "control failed: {control:?}");
        assert_eq!(String::from_utf8_lossy(&control.stdout).trim(), "ok");

        let denied = run_process(
            Path::new("/usr/bin/python3"),
            &["-c".into(), py_probe],
            Duration::from_secs(5),
            &AtomicBool::new(false),
        );
        assert!(
            matches!(denied, Err(WorkerError::Failed { .. })),
            "bwrap child must be denied loopback network: {denied:?}"
        );
        stop.store(true, Ordering::SeqCst);
        assert_eq!(server.join().unwrap_or(0), 1, "only unsandboxed control may reach server");

        // 3. Deadline and cancellation kill sandboxed child promptly.
        let start = Instant::now();
        let err = run_process(
            Path::new("/bin/sleep"),
            &["2".into()],
            Duration::from_millis(120),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(err, WorkerError::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2));

        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let handle = std::thread::spawn(move || {
            run_process(Path::new("/bin/sleep"), &["2".into()], Duration::from_secs(5), &c2)
        });
        std::thread::sleep(Duration::from_millis(80));
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(handle.join().unwrap().unwrap_err(), WorkerError::Cancelled);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_wrapper_validation_and_private_prompt_file_fail_closed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = test_dir("linux-wrapper");
        let cancel = AtomicBool::new(false);
        let no_args: Vec<String> = Vec::new();

        // Missing or non-root-owned wrapper is refused (never falls back unsandboxed).
        let missing = dir.join("missing-bwrap");
        assert!(matches!(
            run_process_via_wrapper_args(&missing, &[], Path::new("/usr/bin/true"), &no_args, Duration::from_secs(1), &cancel, true),
            Err(WorkerError::Isolation(_))
        ));
        let user_owned = dir.join("fake-bwrap");
        std::fs::write(&user_owned, "#!/bin/sh\nexec \"$@\"\n").unwrap();
        std::fs::set_permissions(&user_owned, std::fs::Permissions::from_mode(0o755)).unwrap();
        if unsafe { libc_geteuid() } != 0 {
            assert!(matches!(
                run_process_via_wrapper_args(&user_owned, &[], Path::new("/usr/bin/true"), &no_args, Duration::from_secs(1), &cancel, true),
                Err(WorkerError::Isolation(_))
            ));
        }

        if find_linux_bwrap().is_ok() {
            // Rewrite prompt file is mounted read-only, mode 0600, absent from argv, and deleted on exit.
            let script = dir.join("fake-llama-completion");
            std::fs::write(
                &script,
                "#!/bin/sh\nprev=''\nfor a in \"$@\"; do\n  echo \"ARG:$a\"\n  if [ \"$prev\" = \"-f\" ]; then echo \"MODE:$(stat -c '%a' \"$a\")\"; fi\n  prev=\"$a\"\ndone\n",
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            let prompt = RewritePrompt {
                system: "SYSTEM SECRET".into(),
                user: "transcript secret 9876".into(),
                max_output_tokens: 64,
                estimated_tokens: 80,
            };
            let temp_dir = dir.join("tmp");
            let out = rewrite_with_llama(
                &script,
                &script,
                &prompt,
                PromptTemplate::ChatMl,
                &temp_dir,
                Duration::from_secs(5),
                &cancel,
            )
            .expect("bwrap rewrite_with_llama");
            assert!(out.contains("MODE:600"), "{out}");
            assert!(!out.contains("transcript secret 9876"), "{out}");
            assert!(!out.contains("SYSTEM SECRET"), "{out}");
            let leftover: Vec<_> = std::fs::read_dir(&temp_dir)
                .map(|rd| rd.flatten().collect())
                .unwrap_or_default();
            assert!(leftover.is_empty(), "prompt temp file must be deleted: {leftover:?}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    unsafe fn libc_geteuid() -> u32 {
        extern "C" {
            fn geteuid() -> u32;
        }
        geteuid()
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_appcontainer_denies_loopback_while_control_connects() {
        use std::io::Read;
        use std::net::TcpListener;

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
                        // On Windows Winsock2, accepted sockets inherit the listener's nonblocking
                        // mode. Switch back to blocking with bounded timeouts and drain the HTTP
                        // request before replying + FIN shutdown so curl never sees a TCP RST (56).
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut req = Vec::with_capacity(512);
                        let mut buf = [0u8; 512];
                        while req.len() < 4096 {
                            match stream.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    req.extend_from_slice(&buf[..n]);
                                    if req.windows(4).any(|w| w == b"\r\n\r\n") {
                                        break;
                                    }
                                }
                                Err(e)
                                    if e.kind() == std::io::ErrorKind::WouldBlock
                                        || e.kind() == std::io::ErrorKind::TimedOut =>
                                {
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                        let _ = std::io::Write::write_all(
                            &mut stream,
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        );
                        let _ = std::io::Write::flush(&mut stream);
                        let _ = stream.shutdown(std::net::Shutdown::Write);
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
        let curl = PathBuf::from(r"C:\Windows\System32\curl.exe");
        let url = format!("http://{addr}/");
        let control = std::process::Command::new(&curl)
            .args(["-sS", "--max-time", "3", &url])
            .output()
            .expect("control curl.exe");
        assert!(control.status.success(), "control failed: {control:?}");
        assert_eq!(String::from_utf8_lossy(&control.stdout), "ok");

        let denied = run_process(
            &curl,
            &["-sS".into(), "--max-time".into(), "3".into(), url],
            Duration::from_secs(6),
            &AtomicBool::new(false),
        );
        assert!(
            matches!(denied, Err(WorkerError::Failed { .. })),
            "AppContainer must deny loopback network: {denied:?}"
        );
        stop.store(true, Ordering::SeqCst);
        assert_eq!(server.join().unwrap_or(0), 1, "only unsandboxed control may reach server");
    }

}
