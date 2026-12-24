//! Opt-in local numeric-only latency diagnostics.
//!
//! Records monotonic phase durations and fixed outcome/worker labels to `<dataDir>/logs/latency.jsonl`
//! with owner-only permissions (0600 on Unix). Never stores audio, transcript text, target contents,
//! app names, or file paths.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::paths::HewnPaths;
use crate::store::now_unix;
use crate::workers::TranscriptionTimings;

pub const LATENCY_LOG_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatencyRecord {
    pub schema_version: u32,
    pub created_at_unix: u64,
    pub trigger: String,
    pub outcome: String,
    pub paste_dispatched: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_start: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_from_helper: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_to_wav_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_to_dispatch_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_to_paste_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_to_confirmation_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch_to_confirmation_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_call_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_load_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encode_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decode_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_ms: Option<u64>,
}

impl LatencyRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn from_timings(
        trigger: &str,
        outcome: &str,
        paste_dispatched: bool,
        release_to_wav_ms: Option<u64>,
        release_to_dispatch_ms: Option<u64>,
        release_to_confirmation_ms: Option<u64>,
        dispatch_to_confirmation_ms: Option<u64>,
        worker_call_ms: Option<u64>,
        render_ms: Option<u64>,
        timings: Option<&TranscriptionTimings>,
    ) -> Self {
        Self {
            schema_version: LATENCY_LOG_SCHEMA,
            created_at_unix: now_unix(),
            trigger: sanitize_label(trigger, "unknown"),
            outcome: sanitize_label(outcome, "unknown"),
            paste_dispatched,
            worker: timings.map(|t| sanitize_label(&t.worker, "cli")),
            cold_start: timings.map(|t| t.cold_start),
            fallback_from_helper: timings.map(|t| t.fallback_from_helper),
            release_to_wav_ms,
            release_to_dispatch_ms,
            release_to_paste_ms: if paste_dispatched {
                release_to_dispatch_ms
            } else {
                None
            },
            release_to_confirmation_ms,
            dispatch_to_confirmation_ms,
            worker_call_ms,
            render_ms,
            queue_ms: timings.map(|t| t.queue_ms),
            launch_ms: timings.and_then(|t| t.launch_ms),
            model_load_ms: timings.and_then(|t| t.model_load_ms),
            inference_ms: timings.and_then(|t| t.inference_ms),
            encode_ms: timings.and_then(|t| t.encode_ms),
            decode_ms: timings.and_then(|t| t.decode_ms),
            worker_ms: timings.map(|t| t.worker_ms),
        }
    }
}

fn sanitize_label(raw: &str, fallback: &str) -> String {
    let ok = !raw.is_empty()
        && raw.len() <= 32
        && raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        raw.to_string()
    } else {
        fallback.to_string()
    }
}

pub fn latency_log_path(paths: &HewnPaths) -> PathBuf {
    paths.logs_dir().join("latency.jsonl")
}

/// Append one numeric JSON line to `<dataDir>/logs/latency.jsonl` (0600 on Unix).
/// Never fails dictation on diagnostics I/O errors.
pub fn append_latency_record(paths: &HewnPaths, record: &LatencyRecord) -> std::io::Result<()> {
    let dir = paths.logs_dir();
    fs::create_dir_all(&dir)?;
    let path = latency_log_path(paths);
    let mut line = serde_json::to_vec(record)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push(b'\n');
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    file.write_all(&line)?;
    file.flush()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn clear_latency_log(paths: &HewnPaths) -> std::io::Result<()> {
    let path = latency_log_path(paths);
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_paths(name: &str) -> HewnPaths {
        let dir = std::env::temp_dir().join(format!(
            "hewn-latency-test-{name}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        HewnPaths::new(dir)
    }

    #[test]
    fn latency_log_writes_owner_only_numeric_jsonl_and_clears() {
        let paths = temp_paths("write-clear");
        let timings = TranscriptionTimings {
            worker: "helper".into(),
            cold_start: false,
            queue_ms: 2,
            launch_ms: None,
            model_load_ms: None,
            inference_ms: Some(140),
            encode_ms: Some(40),
            decode_ms: Some(90),
            worker_ms: 150,
            fallback_from_helper: false,
        };
        let rec = LatencyRecord::from_timings(
            "hands-free",
            "pasted",
            true,
            Some(12),
            Some(180),
            Some(220),
            Some(40),
            Some(155),
            Some(3),
            Some(&timings),
        );
        append_latency_record(&paths, &rec).unwrap();
        let path = latency_log_path(&paths);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"worker\":\"helper\""));
        assert!(text.contains("\"releaseToPasteMs\":180"));
        assert!(!text.contains("/tmp"));
        clear_latency_log(&paths).unwrap();
        assert!(!path.exists());
        clear_latency_log(&paths).unwrap();
        let _ = fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn latency_labels_strip_unexpected_text() {
        let rec = LatencyRecord::from_timings(
            "bad/path/with spaces",
            "secret transcript",
            false,
            None,
            Some(50),
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(rec.trigger, "unknown");
        assert_eq!(rec.outcome, "unknown");
        assert_eq!(rec.release_to_paste_ms, None);
    }
}
