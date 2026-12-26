//! Optional warm local speech helper prototype.
//!
//! Enabled by default through `AppSettings.warm_speech_helper`. The helper is a separate
//! child process launched through the same OS network-denial wrapper as `whisper-cli`, with
//! cleared environment, private stdin/stdout pipes and no listening port. It loads the same
//! pinned whisper.cpp model once and handles one active request at a time using fresh
//! per-request decoding state. Any helper failure before delivery falls back once to the
//! original `whisper-cli` path within the original timeout budget (never for cancellation or
//! an isolation refusal). No audio, transcript text, target contents or file paths are ever
//! returned in timing metadata.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;
use serde_json::{json, Value};

use hewn_core::SpokenLanguage;

use crate::workers::{
    clean_whisper_text, is_executable, transcribe_wav_cli_with_task, worker_threads, SpeechTask,
    TranscriptionOutput, TranscriptionTimings, WorkerError,
};

#[cfg(target_os = "macos")]
use crate::workers::{validate_unix_wrapper, WORKER_SANDBOX_PROFILE, WORKER_SANDBOX_WRAPPER};
#[cfg(all(unix, not(target_os = "macos")))]
use crate::workers::{build_linux_bwrap_args, find_linux_bwrap};

pub const HELPER_BIN: &str = "hewn-whisper-helper";
pub const HELPER_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
pub const HELPER_PREPARE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelIdentity {
    id: String,
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

fn model_identity(id: &str, path: &Path) -> Result<ModelIdentity, WorkerError> {
    let meta = std::fs::metadata(path)
        .map_err(|_| WorkerError::NotAvailable("local speech model is unavailable".into()))?;
    if !meta.is_file() {
        return Err(WorkerError::NotAvailable(
            "local speech model is not a regular file".into(),
        ));
    }
    Ok(ModelIdentity {
        id: id.to_string(),
        path: path.to_path_buf(),
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HelperStamp {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

/// Whether a failed helper attempt may fall back once to the original CLI within the remaining
/// timeout budget. Cancellation, OS isolation/policy refusals and exhausted budgets never retry.
fn fallback_eligible(error: &WorkerError, cancel: &AtomicBool, remaining: Duration) -> bool {
    if cancel.load(Ordering::SeqCst) || remaining.is_zero() {
        return false;
    }
    !matches!(error, WorkerError::Cancelled | WorkerError::Isolation(_))
}

fn helper_stamp(path: &Path) -> Result<HelperStamp, WorkerError> {
    if !is_executable(path) {
        return Err(WorkerError::NotAvailable(
            "warm speech helper is not available".into(),
        ));
    }
    let meta = std::fs::metadata(path)
        .map_err(|_| WorkerError::NotAvailable("warm speech helper is unavailable".into()))?;
    Ok(HelperStamp {
        path: path.to_path_buf(),
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

#[cfg(target_os = "macos")]
fn validate_wrapper(wrapper: &Path) -> Result<(), WorkerError> {
    validate_unix_wrapper(wrapper, false)
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct HelperReplyTimings {
    #[serde(default)]
    inference_ms: Option<u64>,
    #[serde(default)]
    encode_ms: Option<u64>,
    #[serde(default)]
    decode_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HelperReply {
    #[serde(rename = "type")]
    kind: String,
    id: u64,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    model_load_ms: Option<u64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    detected_language: Option<String>,
    #[serde(default)]
    timings: Option<HelperReplyTimings>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

fn truncate_message(message: &str, max: usize) -> String {
    let trimmed = message.trim();
    if trimmed.chars().count() <= max {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max).collect();
        out.push('…');
        out
    }
}

fn sanitize_language_label(raw: &str) -> Option<String> {
    let token = raw.trim().to_ascii_lowercase();
    if !token.is_empty()
        && token.len() <= 16
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Some(token)
    } else {
        None
    }
}

enum HelperChild {
    #[cfg(not(target_os = "windows"))]
    Std {
        child: Child,
        stdin: ChildStdin,
    },
    #[cfg(target_os = "windows")]
    Win {
        process: crate::windows_sandbox::SandboxedWindowsProcess,
        stdin: std::fs::File,
    },
}

struct HelperProcess {
    child: HelperChild,
    rx: Receiver<String>,
    reader: Option<JoinHandle<()>>,
    model: ModelIdentity,
    helper: HelperStamp,
    tmp_dir: Option<PathBuf>,
    loaded: bool,
    next_id: u64,
    last_used: Instant,
    model_load_ms: u64,
    spawn_ms: u64,
}

impl HelperProcess {
    fn spawn(
        helper_bin: &Path,
        model: ModelIdentity,
        tmp_dir: Option<&Path>,
    ) -> Result<Self, WorkerError> {
        #[cfg(not(any(unix, target_os = "windows")))]
        {
            let _ = (helper_bin, model, tmp_dir);
            Err(WorkerError::Isolation(
                "OS network isolation for the warm speech helper is not implemented on this platform build, so the helper was not started. Nothing was sent anywhere."
                    .into(),
            ))
        }
        #[cfg(target_os = "macos")]
        {
            let helper = helper_stamp(helper_bin)?;
            let wrapper = Path::new(WORKER_SANDBOX_WRAPPER);
            validate_wrapper(wrapper)?;
            let started = Instant::now();
            let mut command = Command::new(wrapper);
            command
                .arg("-p")
                .arg(WORKER_SANDBOX_PROFILE)
                .arg(helper_bin)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("LC_ALL", "C")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = command.spawn().map_err(|e| {
                WorkerError::Isolation(format!(
                    "could not start sandboxed speech helper ({e}); the helper was not started"
                ))
            })?;
            let spawn_ms = started.elapsed().as_millis() as u64;
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| WorkerError::Spawn("speech helper stdin unavailable".into()))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| WorkerError::Spawn("speech helper stdout unavailable".into()))?;
            let (tx, rx) = mpsc::channel::<String>();
            let reader = thread::Builder::new()
                .name("hewn-helper-reader".into())
                .spawn(move || {
                    let reader = BufReader::new(stdout);
                    for line in reader.lines() {
                        match line {
                            Ok(line) => {
                                if tx.send(line).is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                })
                .ok();
            Ok(Self {
                child: HelperChild::Std { child, stdin },
                rx,
                reader,
                model,
                helper,
                tmp_dir: tmp_dir.map(Path::to_path_buf),
                loaded: false,
                next_id: 1,
                last_used: Instant::now(),
                model_load_ms: 0,
                spawn_ms,
            })
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let helper = helper_stamp(helper_bin)?;
            let wrapper = find_linux_bwrap()?;
            let mut read_paths: Vec<&Path> = vec![model.path.as_path()];
            if let Some(dir) = tmp_dir {
                read_paths.push(dir);
            }
            let bwrap_args = build_linux_bwrap_args(helper_bin, &read_paths);
            let started = Instant::now();
            let mut command = Command::new(&wrapper);
            command
                .args(&bwrap_args)
                .arg(helper_bin)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("LC_ALL", "C")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = command.spawn().map_err(|e| {
                WorkerError::Isolation(format!(
                    "could not start bubblewrap-isolated speech helper ({e}); the helper was not started"
                ))
            })?;
            let spawn_ms = started.elapsed().as_millis() as u64;
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| WorkerError::Spawn("speech helper stdin unavailable".into()))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| WorkerError::Spawn("speech helper stdout unavailable".into()))?;
            let (tx, rx) = mpsc::channel::<String>();
            let reader = thread::Builder::new()
                .name("hewn-helper-reader".into())
                .spawn(move || {
                    let reader = BufReader::new(stdout);
                    for line in reader.lines() {
                        match line {
                            Ok(line) => {
                                if tx.send(line).is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                })
                .ok();
            Ok(Self {
                child: HelperChild::Std { child, stdin },
                rx,
                reader,
                model,
                helper,
                tmp_dir: tmp_dir.map(Path::to_path_buf),
                loaded: false,
                next_id: 1,
                last_used: Instant::now(),
                model_load_ms: 0,
                spawn_ms,
            })
        }
        #[cfg(target_os = "windows")]
        {
            let helper = helper_stamp(helper_bin)?;
            let mut read_paths: Vec<&Path> = vec![model.path.as_path()];
            if let Some(dir) = tmp_dir {
                read_paths.push(dir);
            }
            let started = Instant::now();
            let mut process = crate::windows_sandbox::SandboxedWindowsProcess::spawn(
                helper_bin,
                &[],
                &read_paths,
                true,
            )?;
            let spawn_ms = started.elapsed().as_millis() as u64;
            let stdin = process
                .stdin
                .take()
                .ok_or_else(|| WorkerError::Spawn("speech helper stdin unavailable".into()))?;
            let stdout = process
                .stdout
                .take()
                .ok_or_else(|| WorkerError::Spawn("speech helper stdout unavailable".into()))?;
            let (tx, rx) = mpsc::channel::<String>();
            let reader = thread::Builder::new()
                .name("hewn-helper-reader".into())
                .spawn(move || {
                    let reader = BufReader::new(stdout);
                    for line in reader.lines() {
                        match line {
                            Ok(line) => {
                                if tx.send(line).is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                })
                .ok();
            Ok(Self {
                child: HelperChild::Win { process, stdin },
                rx,
                reader,
                model,
                helper,
                tmp_dir: tmp_dir.map(Path::to_path_buf),
                loaded: false,
                next_id: 1,
                last_used: Instant::now(),
                model_load_ms: 0,
                spawn_ms,
            })
        }
    }

    fn stop(&mut self) {
        match &mut self.child {
            #[cfg(not(target_os = "windows"))]
            HelperChild::Std { child, .. } => {
                let _ = child.kill();
                let _ = child.wait();
            }
            #[cfg(target_os = "windows")]
            HelperChild::Win { process, .. } => {
                process.terminate();
            }
        }
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }

    fn terminate(mut self) {
        self.stop();
    }

    fn is_alive(&mut self) -> bool {
        match &mut self.child {
            #[cfg(not(target_os = "windows"))]
            HelperChild::Std { child, .. } => matches!(child.try_wait(), Ok(None)),
            #[cfg(target_os = "windows")]
            HelperChild::Win { process, .. } => process.try_wait_exit_code().is_none(),
        }
    }

    fn helper_matches(&self, helper: &HelperStamp) -> bool {
        &self.helper == helper
    }

    fn next_request_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(2);
        id
    }

    fn send_json(&mut self, value: &Value) -> Result<(), WorkerError> {
        let mut line =
            serde_json::to_string(value).map_err(|e| WorkerError::InvalidOutput(e.to_string()))?;
        line.push('\n');
        let res = match &mut self.child {
            #[cfg(not(target_os = "windows"))]
            HelperChild::Std { stdin, .. } => {
                stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush())
            }
            #[cfg(target_os = "windows")]
            HelperChild::Win { stdin, .. } => {
                stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush())
            }
        };
        res.map_err(|e| WorkerError::Failed {
            status: "helper_write".into(),
            stderr: e.to_string(),
        })
    }

    fn ensure_loaded(
        &mut self,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<u64, WorkerError> {
        if self.loaded {
            return Ok(self.model_load_ms);
        }
        let id = self.next_request_id();
        let model_path = self.model.path.to_string_lossy().to_string();
        self.send_json(&json!({
            "type": "load",
            "id": id,
            "model": model_path,
        }))?;
        let reply = wait_reply(&self.rx, id, deadline, cancel)?;
        if reply.kind != "ready" {
            return Err(WorkerError::InvalidOutput(
                "speech helper did not confirm model load".into(),
            ));
        }
        let load_ms = reply.model_load_ms.unwrap_or(self.spawn_ms);
        self.model_load_ms = load_ms;
        self.loaded = true;
        self.last_used = Instant::now();
        Ok(load_ms)
    }
}

impl Drop for HelperProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn wait_reply(
    rx: &Receiver<String>,
    expected_id: u64,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<HelperReply, WorkerError> {
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(WorkerError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(WorkerError::TimedOut);
        }
        let wait = (deadline - now).min(Duration::from_millis(10));
        match rx.recv_timeout(wait) {
            Ok(line) => {
                let reply: HelperReply = serde_json::from_str(&line).map_err(|e| {
                    WorkerError::InvalidOutput(format!("malformed speech helper reply: {e}"))
                })?;
                if reply.id != expected_id {
                    return Err(WorkerError::InvalidOutput(format!(
                        "stale speech helper reply id {} (expected {expected_id})",
                        reply.id
                    )));
                }
                if !reply.ok || reply.kind == "error" {
                    let code = reply.code.unwrap_or_else(|| "helper_error".into());
                    let message = reply
                        .message
                        .unwrap_or_else(|| "speech helper failed".into());
                    return Err(WorkerError::Failed {
                        status: format!("helper:{code}"),
                        stderr: truncate_message(&message, 160),
                    });
                }
                if reply.kind != "ready" && reply.kind != "result" {
                    return Err(WorkerError::InvalidOutput(format!(
                        "unexpected speech helper reply type {}",
                        reply.kind
                    )));
                }
                return Ok(reply);
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(WorkerError::Failed {
                    status: "helper_exited".into(),
                    stderr: "speech helper exited unexpectedly".into(),
                })
            }
        }
    }
}

fn lock_slot<'a>(
    slot: &'a Mutex<Option<HelperProcess>>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<MutexGuard<'a, Option<HelperProcess>>, WorkerError> {
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(WorkerError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(WorkerError::TimedOut);
        }
        match slot.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
            Err(TryLockError::Poisoned(_)) => {
                return Err(WorkerError::Failed {
                    status: "helper_lock".into(),
                    stderr: "speech helper state lock is poisoned".into(),
                })
            }
        }
    }
}

struct PrepareOutcome {
    warm: bool,
    launch_ms: u64,
    model_load_ms: u64,
}

fn prepare_locked(
    slot: &mut Option<HelperProcess>,
    helper_bin: &Path,
    model: &ModelIdentity,
    tmp_dir: Option<&Path>,
    idle_timeout: Option<Duration>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<PrepareOutcome, WorkerError> {
    let helper = match helper_stamp(helper_bin) {
        Ok(helper) => helper,
        Err(error) => {
            if let Some(old) = slot.take() {
                old.terminate();
            }
            return Err(error);
        }
    };
    if let Some(proc) = slot.as_mut() {
        let expired = idle_timeout
            .map(|timeout| proc.last_used.elapsed() >= timeout)
            .unwrap_or(false);
        let tmp_matches = match (proc.tmp_dir.as_deref(), tmp_dir) {
            (Some(existing), Some(requested)) => existing == requested,
            (None, Some(_)) => false,
            _ => true,
        };
        let matches = proc.loaded
            && &proc.model == model
            && proc.helper_matches(&helper)
            && tmp_matches
            && proc.is_alive();
        if matches && !expired {
            proc.last_used = Instant::now();
            return Ok(PrepareOutcome {
                warm: true,
                launch_ms: 0,
                model_load_ms: proc.model_load_ms,
            });
        }
        if let Some(old) = slot.take() {
            old.terminate();
        }
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(WorkerError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(WorkerError::TimedOut);
    }
    let mut proc = HelperProcess::spawn(helper_bin, model.clone(), tmp_dir)?;
    let launch_ms = proc.spawn_ms;
    match proc.ensure_loaded(deadline, cancel) {
        Ok(model_load_ms) => {
            let outcome = PrepareOutcome {
                warm: false,
                launch_ms,
                model_load_ms,
            };
            *slot = Some(proc);
            Ok(outcome)
        }
        Err(error) => {
            proc.terminate();
            Err(error)
        }
    }
}

struct Inner {
    slot: Mutex<Option<HelperProcess>>,
    shutdown: AtomicBool,
    /// Idle expiry in milliseconds; `0` keeps the helper loaded until memory pressure or quit.
    idle_timeout_ms: AtomicU64,
    temp_dir: Option<PathBuf>,
}

pub struct WarmSpeechManager {
    inner: Arc<Inner>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperPrepareReport {
    pub warm: bool,
    pub queue_ms: u64,
    pub launch_ms: u64,
    pub model_load_ms: u64,
}

impl WarmSpeechManager {
    pub fn new(idle_timeout: Duration) -> Self {
        Self::with_temp_dir_opt(idle_timeout, None)
    }

    pub fn with_temp_dir(idle_timeout: Duration, temp_dir: PathBuf) -> Self {
        Self::with_temp_dir_opt(idle_timeout, Some(temp_dir))
    }

    fn with_temp_dir_opt(idle_timeout: Duration, temp_dir: Option<PathBuf>) -> Self {
        let idle_ms = idle_timeout.as_millis().min(u64::MAX as u128) as u64;
        let inner = Arc::new(Inner {
            slot: Mutex::new(None),
            shutdown: AtomicBool::new(false),
            idle_timeout_ms: AtomicU64::new(idle_ms),
            temp_dir,
        });
        spawn_idle_monitor(Arc::downgrade(&inner));
        Self { inner }
    }

    pub fn set_idle_timeout(&self, timeout: Option<Duration>) {
        let ms = timeout
            .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        self.inner.idle_timeout_ms.store(ms, Ordering::Relaxed);
    }

    fn current_idle_timeout(&self) -> Option<Duration> {
        let ms = self.inner.idle_timeout_ms.load(Ordering::Relaxed);
        if ms == 0 {
            None
        } else {
            Some(Duration::from_millis(ms))
        }
    }

    pub fn release(&self) -> bool {
        let taken = match self.inner.slot.lock() {
            Ok(mut guard) => guard.take(),
            Err(_) => None,
        };
        match taken {
            Some(proc) => {
                proc.terminate();
                true
            }
            None => false,
        }
    }

    /// Release without waiting for a transcription that is still running. For UI threads.
    pub fn release_in_background(&self) {
        let manager = Self { inner: self.inner.clone() };
        thread::spawn(move || manager.release());
    }

    pub fn shutdown(&self) {
        self.inner.shutdown.store(true, Ordering::SeqCst);
        let _ = self.release();
    }

    pub fn prepare(
        &self,
        helper_bin: &Path,
        model_id: &str,
        model_path: &Path,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<HelperPrepareReport, WorkerError> {
        if self.inner.shutdown.load(Ordering::SeqCst) {
            return Err(WorkerError::NotAvailable("warm speech helper is stopped".into()));
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(WorkerError::Cancelled);
        }
        let start = Instant::now();
        let deadline = start + timeout;
        let model = match model_identity(model_id, model_path) {
            Ok(model) => model,
            Err(error) => {
                let _ = self.release();
                return Err(error);
            }
        };
        let mut guard = lock_slot(&self.inner.slot, deadline, cancel)?;
        let queue_ms = start.elapsed().as_millis() as u64;
        let outcome = prepare_locked(
            &mut guard,
            helper_bin,
            &model,
            self.inner.temp_dir.as_deref(),
            self.current_idle_timeout(),
            deadline,
            cancel,
        )?;
        Ok(HelperPrepareReport {
            warm: outcome.warm,
            queue_ms,
            launch_ms: outcome.launch_ms,
            model_load_ms: outcome.model_load_ms,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn transcribe(
        &self,
        helper_bin: &Path,
        model_id: &str,
        model_path: &Path,
        wav_path: &Path,
        language: SpokenLanguage,
        task: SpeechTask,
        threads: u32,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<TranscriptionOutput, WorkerError> {
        if self.inner.shutdown.load(Ordering::SeqCst) {
            return Err(WorkerError::NotAvailable("warm speech helper is stopped".into()));
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(WorkerError::Cancelled);
        }
        let started = Instant::now();
        let deadline = started + timeout;
        let model = match model_identity(model_id, model_path) {
            Ok(model) => model,
            Err(error) => {
                let _ = self.release();
                return Err(error);
            }
        };
        let mut guard = lock_slot(&self.inner.slot, deadline, cancel)?;
        let queue_ms = started.elapsed().as_millis() as u64;
        let tmp_dir_owned = self
            .inner
            .temp_dir
            .clone()
            .or_else(|| wav_path.parent().map(Path::to_path_buf));
        let outcome = prepare_locked(
            &mut guard,
            helper_bin,
            &model,
            tmp_dir_owned.as_deref(),
            self.current_idle_timeout(),
            deadline,
            cancel,
        )?;
        let cold_start = !outcome.warm;
        let launch_ms = if cold_start {
            Some(outcome.launch_ms)
        } else {
            None
        };
        let model_load_ms = if cold_start {
            Some(outcome.model_load_ms)
        } else {
            None
        };

        let request_error: WorkerError = {
            let proc = match guard.as_mut() {
                Some(proc) => proc,
                None => {
                    return Err(WorkerError::InvalidOutput(
                        "speech helper disappeared before request".into(),
                    ))
                }
            };
            let id = proc.next_request_id();
            let wav = wav_path.to_string_lossy().to_string();
            let language_code = language.to_whisper_code();
            let task_code = match task {
                SpeechTask::Transcribe => "transcribe",
                SpeechTask::TranslateToEnglish => "translateToEnglish",
            };
            match proc.send_json(&json!({
                "type": "transcribe",
                "id": id,
                "wav": wav,
                "language": language_code,
                "task": task_code,
                "threads": threads,
            })) {
                Ok(()) => {
                    let inference_started = Instant::now();
                    match wait_reply(&proc.rx, id, deadline, cancel) {
                        Ok(reply) => {
                            let round_trip_ms =
                                inference_started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                            let raw = reply.text.unwrap_or_default();
                            let text = clean_whisper_text(&raw);
                            if text.is_empty() {
                                // The helper is healthy, so keep it for the next dictation.
                                proc.last_used = Instant::now();
                                return Err(WorkerError::NoSpeech);
                            } else {
                                let detected = reply
                                    .detected_language
                                    .as_deref()
                                    .and_then(sanitize_language_label);
                                let reply_timings = reply.timings.unwrap_or_default();
                                proc.last_used = Instant::now();
                                let worker_ms = started
                                    .elapsed()
                                    .as_millis()
                                    .min(u64::MAX as u128)
                                    as u64;
                                return Ok(TranscriptionOutput {
                                    text,
                                    detected_language: detected,
                                    elapsed_ms: worker_ms,
                                    timings: TranscriptionTimings {
                                        worker: "helper".into(),
                                        cold_start,
                                        queue_ms,
                                        launch_ms,
                                        model_load_ms,
                                        inference_ms: Some(
                                            reply_timings
                                                .inference_ms
                                                .unwrap_or(round_trip_ms),
                                        ),
                                        encode_ms: reply_timings.encode_ms,
                                        decode_ms: reply_timings.decode_ms,
                                        worker_ms,
                                        fallback_from_helper: false,
                                    },
                                });
                            }
                        }
                        Err(error) => error,
                    }
                }
                Err(error) => error,
            }
        };
        // Discard stale output and kill the helper process; the next option is CLI fallback.
        if let Some(proc) = guard.take() {
            proc.terminate();
        }
        Err(request_error)
    }

    #[cfg(test)]
    fn has_process(&self) -> bool {
        self.inner
            .slot
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }
}

fn spawn_idle_monitor(weak: Weak<Inner>) {
    let _ = thread::Builder::new()
        .name("hewn-helper-idle".into())
        .spawn(move || loop {
            thread::sleep(Duration::from_millis(500));
            let Some(inner) = weak.upgrade() else { return };
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            let expired = match inner.slot.try_lock() {
                Ok(mut guard) => {
                    let ms = inner.idle_timeout_ms.load(Ordering::Relaxed);
                    let idle = if ms == 0 {
                        false
                    } else {
                        let timeout = Duration::from_millis(ms);
                        guard
                            .as_ref()
                            .map(|proc| proc.last_used.elapsed() >= timeout)
                            .unwrap_or(false)
                    };
                    if idle {
                        guard.take()
                    } else {
                        None
                    }
                }
                Err(_) => None,
            };
            if let Some(proc) = expired {
                proc.terminate();
            }
        });
}

/// Transcribe with the warm helper when explicitly enabled and available, otherwise the
/// original `whisper-cli`. Helper failures before delivery discard stale state and fall back
/// once to CLI within the original timeout budget. Cancellation and sandbox isolation refusals
/// never trigger a fallback.
#[allow(clippy::too_many_arguments)]
pub fn transcribe_speech(
    whisper_cli: &Path,
    helper_bin: Option<&Path>,
    manager: Option<&WarmSpeechManager>,
    model_id: &str,
    model_path: &Path,
    wav_path: &Path,
    language: SpokenLanguage,
    task: SpeechTask,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<TranscriptionOutput, WorkerError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(WorkerError::Cancelled);
    }
    let helper = match (helper_bin.filter(|p| is_executable(p)), manager) {
        (Some(bin), Some(manager)) => Some((bin, manager)),
        _ => None,
    };
    let Some((helper_bin, manager)) = helper else {
        return transcribe_wav_cli_with_task(
            whisper_cli,
            model_path,
            wav_path,
            language,
            task,
            timeout,
            cancel,
            false,
        );
    };

    let deadline = Instant::now() + timeout;
    let threads = worker_threads();
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(WorkerError::TimedOut);
    }
    match manager.transcribe(
        helper_bin,
        model_id,
        model_path,
        wav_path,
        language,
        task,
        threads,
        remaining,
        cancel,
    ) {
        Ok(output) => Ok(output),
        Err(WorkerError::Cancelled) => Err(WorkerError::Cancelled),
        // Another run would hear the same silence.
        Err(error @ (WorkerError::Isolation(_) | WorkerError::NoSpeech)) => Err(error),
        Err(WorkerError::NotAvailable(_)) => {
            let _ = manager.release();
            if cancel.load(Ordering::SeqCst) {
                return Err(WorkerError::Cancelled);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(WorkerError::TimedOut);
            }
            transcribe_wav_cli_with_task(
                whisper_cli,
                model_path,
                wav_path,
                language,
                task,
                remaining,
                cancel,
                false,
            )
        }
        Err(first_error) => {
            let _ = manager.release();
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !fallback_eligible(&first_error, cancel, remaining) {
                if cancel.load(Ordering::SeqCst) {
                    return Err(WorkerError::Cancelled);
                }
                return Err(first_error);
            }
            transcribe_wav_cli_with_task(
                whisper_cli,
                model_path,
                wav_path,
                language,
                task,
                remaining,
                cancel,
                true,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_labels_are_sanitized_for_protocol_metadata() {
        assert_eq!(sanitize_language_label(" EN "), Some("en".into()));
        assert_eq!(sanitize_language_label("hi-in"), Some("hi-in".into()));
        assert_eq!(sanitize_language_label("<script>"), None);
        assert_eq!(sanitize_language_label(""), None);
        assert_eq!(sanitize_language_label(&"a".repeat(20)), None);
    }

    #[test]
    fn helper_reply_parser_requires_matching_session_id_and_ok_status() {
        let rx_channel = |line: &str| {
            let (tx, rx) = mpsc::channel();
            tx.send(line.to_string()).unwrap();
            rx
        };
        let now = Instant::now() + Duration::from_secs(1);
        let cancel = AtomicBool::new(false);
        let ready = wait_reply(
            &rx_channel(r#"{"type":"ready","id":7,"ok":true,"modelLoadMs":321}"#),
            7,
            now,
            &cancel,
        )
        .unwrap();
        assert_eq!(ready.kind, "ready");
        assert_eq!(ready.model_load_ms, Some(321));

        let stale = wait_reply(
            &rx_channel(r#"{"type":"result","id":6,"ok":true,"text":"stale"}"#),
            7,
            now,
            &cancel,
        )
        .unwrap_err();
        assert!(matches!(stale, WorkerError::InvalidOutput(ref m) if m.contains("stale")));

        let error = wait_reply(
            &rx_channel(r#"{"type":"error","id":7,"ok":false,"code":"model_load_failed","message":"failed"}"#),
            7,
            now,
            &cancel,
        )
        .unwrap_err();
        assert!(matches!(error, WorkerError::Failed { ref status, .. } if status == "helper:model_load_failed"));

        let malformed = wait_reply(&rx_channel("not json"), 7, now, &cancel).unwrap_err();
        assert!(matches!(malformed, WorkerError::InvalidOutput(_)));
    }

    #[test]
    fn wait_reply_respects_cancellation_and_deadline() {
        let (_tx, rx) = mpsc::channel::<String>();
        let cancel = AtomicBool::new(false);
        let err = wait_reply(&rx, 1, Instant::now() + Duration::from_millis(15), &cancel).unwrap_err();
        assert_eq!(err, WorkerError::TimedOut);

        let cancel2 = AtomicBool::new(true);
        let err = wait_reply(&rx, 1, Instant::now() + Duration::from_secs(1), &cancel2).unwrap_err();
        assert_eq!(err, WorkerError::Cancelled);
    }

    #[test]
    fn helper_spawn_uses_os_isolation_or_fails_closed() {
        #[cfg(not(any(target_os = "macos", all(unix, not(target_os = "macos")), target_os = "windows")))]
        {
            let model = ModelIdentity {
                id: "m".into(),
                path: PathBuf::from("/tmp/m.bin"),
                len: 1,
                modified: None,
            };
            let err = HelperProcess::spawn(Path::new("/bin/true"), model, None);
            assert!(
                matches!(err, Err(WorkerError::Isolation(_))),
                "helper spawn must fail closed without OS isolation"
            );
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use std::os::unix::fs::PermissionsExt;
            if find_linux_bwrap().is_ok() {
                let dir = std::env::temp_dir().join(format!("hewn-helper-bwrap-{}", std::process::id()));
                let tmp_dir = dir.join("tmp");
                std::fs::create_dir_all(&tmp_dir).unwrap();
                let model_path = dir.join("model.bin");
                std::fs::write(&model_path, b"model").unwrap();
                let wav_path = tmp_dir.join("capture.wav");
                std::fs::write(&wav_path, b"wav").unwrap();
                let script = dir.join("mock-helper");
                std::fs::write(
                    &script,
                    "#!/usr/bin/env python3\nimport json, sys, os\nfor line in sys.stdin:\n    r = json.loads(line)\n    if r['type'] == 'load':\n        ok = os.path.isfile(r['model'])\n        print(json.dumps({'type':'ready','id':r['id'],'ok':ok,'modelLoadMs':7}), flush=True)\n    elif r['type'] == 'transcribe':\n        ok = os.path.isfile(r['wav'])\n        print(json.dumps({'type':'result','id':r['id'],'ok':ok,'text':'hello from bwrap','detectedLanguage':'en','timings':{'inferenceMs':9}}), flush=True)\n",
                )
                .unwrap();
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
                let manager = WarmSpeechManager::with_temp_dir(Duration::from_secs(10), tmp_dir.clone());
                let cancel = AtomicBool::new(false);
                let out = manager
                    .transcribe(
                        &script,
                        "m",
                        &model_path,
                        &wav_path,
                        SpokenLanguage::Auto,
                        SpeechTask::Transcribe,
                        2,
                        Duration::from_secs(5),
                        &cancel,
                    )
                    .expect("bwrap helper transcribe");
                assert_eq!(out.text, "hello from bwrap");
                assert_eq!(out.detected_language.as_deref(), Some("en"));
                assert_eq!(out.timings.worker, "helper");
                assert!(out.timings.cold_start);
                manager.shutdown();
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        let manager = WarmSpeechManager::new(Duration::from_millis(50));
        let cancel = AtomicBool::new(false);
        let err = transcribe_speech(
            Path::new("/bin/true"),
            Some(Path::new("/bin/true")),
            Some(&manager),
            "m",
            Path::new("/tmp/m.bin"),
            Path::new("/tmp/a.wav"),
            SpokenLanguage::Auto,
            SpeechTask::Transcribe,
            Duration::from_millis(100),
            &cancel,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            // On Linux /bin/true runs as whisper-cli and writes nothing.
            WorkerError::NotAvailable(_) | WorkerError::Isolation(_) | WorkerError::NoSpeech
        ));
        manager.shutdown();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn silence_keeps_the_helper_and_does_not_run_the_cli() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("hewn-helper-silence-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("model.bin");
        std::fs::write(&model, b"model").unwrap();
        let script = dir.join("mock-helper");
        std::fs::write(
            &script,
            r#"#!/bin/sh
while IFS= read -r line; do
  id=${line#*\"id\":}; id=${id%%[,\}]*}
  case "$line" in
    *'"type":"load"'*) echo "{\"type\":\"ready\",\"id\":$id,\"ok\":true,\"modelLoadMs\":1}" ;;
    *) echo "{\"type\":\"result\",\"id\":$id,\"ok\":true,\"text\":\"[BLANK_AUDIO]\"}" ;;
  esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let manager = WarmSpeechManager::new(Duration::from_secs(10));
        for _ in 0..2 {
            let result = transcribe_speech(
                Path::new("/nonexistent/whisper-cli"),
                Some(&script),
                Some(&manager),
                "m",
                &model,
                &dir.join("a.wav"),
                SpokenLanguage::Auto,
                SpeechTask::Transcribe,
                Duration::from_secs(10),
                &AtomicBool::new(false),
            );
            assert_eq!(result.unwrap_err(), WorkerError::NoSpeech);
            assert!(manager.has_process(), "silence must not stop the helper");
        }
        manager.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fallback_eligibility_never_retries_cancellation_or_isolation() {
        let remaining = Duration::from_millis(100);
        let cancel = AtomicBool::new(false);
        assert!(super::fallback_eligible(
            &WorkerError::Failed { status: "helper_exited".into(), stderr: String::new() },
            &cancel,
            remaining
        ));
        assert!(super::fallback_eligible(
            &WorkerError::InvalidOutput("bad reply".into()),
            &cancel,
            remaining
        ));
        assert!(!super::fallback_eligible(
            &WorkerError::Cancelled,
            &cancel,
            remaining
        ));
        assert!(!super::fallback_eligible(
            &WorkerError::Isolation("sandbox refused".into()),
            &cancel,
            remaining
        ));
        assert!(!super::fallback_eligible(
            &WorkerError::Failed { status: "x".into(), stderr: String::new() },
            &cancel,
            Duration::ZERO
        ));
        let cancelled = AtomicBool::new(true);
        assert!(!super::fallback_eligible(
            &WorkerError::Failed { status: "x".into(), stderr: String::new() },
            &cancelled,
            remaining
        ));
    }

    #[test]
    fn helper_can_be_released_idempotently_and_shutdown_sticks() {
        let manager = WarmSpeechManager::new(Duration::from_millis(100));
        assert!(!manager.has_process());
        assert!(!manager.release());
        manager.shutdown();
        let cancel = AtomicBool::new(false);
        let err = manager
            .prepare(
                Path::new("/bin/true"),
                "m",
                Path::new("/tmp/missing-model.bin"),
                Duration::from_millis(50),
                &cancel,
            )
            .unwrap_err();
        assert!(matches!(err, WorkerError::NotAvailable(_)));
    }
}
