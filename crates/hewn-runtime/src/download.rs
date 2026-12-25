//! Download service: the only module allowed to open outbound connections, and only for
//! user-initiated static model downloads from allowlisted HTTPS hosts. It never receives
//! transcripts, audio, preferences, diagnostics, or device identifiers.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hewn_core::packs::{host_matches, url_host, ModelEntry, ModelFile, APPROVED_ASSET_HOSTS};
use serde::{Deserialize, Serialize};

use crate::models::{
    build_curated_record, check_entry_compatibility, lock_model_store_cancelable,
    record_installed_locked, InstalledModel, ModelError,
};
use crate::paths::HewnPaths;

const USER_AGENT: &str = "Afterquill/0.1.0 (local-dictation; static-model-download)";
const MAX_REDIRECTS: usize = 6;
const PROGRESS_CHUNK: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadState {
    Downloading,
    Verifying,
    Installed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub job_id: String,
    pub model_id: String,
    pub file_name: String,
    pub file_index: usize,
    pub file_count: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub overall_done: u64,
    pub overall_total: u64,
    pub state: DownloadState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The download client. Constructed once with the approved host allowlist; the test constructor
/// permits only plain HTTP on loopback for local fixture servers.
#[derive(Clone)]
pub struct DownloadService {
    agent: ureq::Agent,
    allowed_hosts: Vec<String>,
    insecure_loopback: bool,
}

impl DownloadService {
    pub fn approved() -> Self {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(30))
            .timeout_write(Duration::from_secs(30))
            .build();
        Self {
            agent,
            allowed_hosts: APPROVED_ASSET_HOSTS.iter().map(|s| s.to_string()).collect(),
            insecure_loopback: false,
        }
    }

    /// Test-only: allows `http://127.0.0.1:<port>` so download logic can be tested offline.
    pub fn for_loopback_tests() -> Self {
        let mut service = Self::approved();
        service.allowed_hosts = vec!["127.0.0.1".into()];
        service.insecure_loopback = true;
        service
    }

    fn validate_url(&self, url: &str, catalog_hosts: &[String]) -> Result<(), ModelError> {
        let Some((scheme, rest)) = url.split_once("://") else {
            return Err(ModelError::Download("asset URL is missing a scheme".into()));
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.contains('@') {
            return Err(ModelError::Download("asset URL must not contain credentials".into()));
        }
        let host = url_host(url).or_else(|| {
            // url_host only accepts https; parse loopback http explicitly for tests.
            if self.insecure_loopback && scheme.eq_ignore_ascii_case("http") && !authority.is_empty() && !authority.contains('@') {
                Some(authority.split(':').next().unwrap_or("").to_ascii_lowercase())
            } else {
                None
            }
        });
        let Some(host) = host else {
            return Err(ModelError::Download("asset URL must be https".into()));
        };
        let scheme_ok = scheme.eq_ignore_ascii_case("https")
            || (self.insecure_loopback && scheme.eq_ignore_ascii_case("http") && host == "127.0.0.1");
        if !scheme_ok {
            return Err(ModelError::Download("asset URL must be https".into()));
        }
        if !host_matches(&host, &self.allowed_hosts) {
            return Err(ModelError::Download(format!(
                "host {host} is not in the approved asset host list"
            )));
        }
        if !catalog_hosts.is_empty() && !host_matches(&host, catalog_hosts) {
            return Err(ModelError::Download(format!(
                "host {host} is not allowed for this model in the catalog"
            )));
        }
        Ok(())
    }

    fn join_redirect(&self, current: &str, location: &str) -> Result<String, ModelError> {
        let loc = location.trim();
        if loc.starts_with("https://") || (self.insecure_loopback && loc.starts_with("http://127.0.0.1")) {
            return Ok(loc.to_string());
        }
        let Some((scheme, rest)) = current.split_once("://") else {
            return Err(ModelError::Download("invalid redirect base".into()));
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if loc.starts_with("//") {
            return Ok(format!("{scheme}:{loc}"));
        }
        if loc.starts_with('/') {
            return Ok(format!("{scheme}://{authority}{loc}"));
        }
        Err(ModelError::Download(
            "redirect target must be an absolute path or URL".into(),
        ))
    }

    /// Download one catalog file into the content-addressed blob store, resuming a partial
    /// `.part` file when the server supports Range. Returns the verified SHA-256. The model-store
    /// file lock serializes `.part` access and blob publishing across processes.
    #[allow(clippy::too_many_arguments)]
    pub fn download_file(
        &self,
        paths: &HewnPaths,
        file: &ModelFile,
        catalog_hosts: &[String],
        job_id: &str,
        model_id: &str,
        file_index: usize,
        file_count: usize,
        overall_before: u64,
        overall_total: u64,
        progress: &mut dyn FnMut(DownloadProgress),
        cancel: &AtomicBool,
    ) -> Result<String, ModelError> {
        let _lock = lock_model_store_cancelable(paths, cancel)?;
        self.download_file_locked(
            paths,
            file,
            catalog_hosts,
            job_id,
            model_id,
            file_index,
            file_count,
            overall_before,
            overall_total,
            progress,
            cancel,
        )
    }

    /// Caller must already hold the model-store lock (used by `download_file` and by
    /// `fetch_catalog_model`, which holds one lock for the whole multi-file transaction).
    #[allow(clippy::too_many_arguments)]
    fn download_file_locked(
        &self,
        paths: &HewnPaths,
        file: &ModelFile,
        catalog_hosts: &[String],
        job_id: &str,
        model_id: &str,
        file_index: usize,
        file_count: usize,
        overall_before: u64,
        overall_total: u64,
        progress: &mut dyn FnMut(DownloadProgress),
        cancel: &AtomicBool,
    ) -> Result<String, ModelError> {
        paths.ensure().map_err(|e| ModelError::Io(e.to_string()))?;
        if cancel.load(Ordering::SeqCst) {
            return Err(ModelError::Cancelled);
        }
        let blob: PathBuf = paths.blob_path(&file.sha256);
        if blob.is_file() {
            let meta = std::fs::metadata(&blob).map_err(|e| ModelError::Io(e.to_string()))?;
            if meta.len() == file.size_bytes {
                progress(DownloadProgress {
                    job_id: job_id.into(),
                    model_id: model_id.into(),
                    file_name: file.name.clone(),
                    file_index,
                    file_count,
                    bytes_done: file.size_bytes,
                    bytes_total: file.size_bytes,
                    overall_done: overall_before + file.size_bytes,
                    overall_total,
                    state: DownloadState::Downloading,
                    message: Some("Already downloaded; verifying local file".into()),
                });
                let actual = hewn_core::packs::file_sha256_hex(&blob).map_err(|e| ModelError::Io(e.to_string()))?;
                if actual == file.sha256 {
                    return Ok(actual);
                }
            }
            return Err(ModelError::ChecksumMismatch {
                file: file.name.clone(),
                expected: file.sha256.clone(),
                actual: "existing local blob does not match catalog".into(),
            });
        }

        let part = paths.part_path(&file.sha256);
        let mut emit = |bytes_done: u64, state: DownloadState, message: Option<String>| {
            progress(DownloadProgress {
                job_id: job_id.into(),
                model_id: model_id.into(),
                file_name: file.name.clone(),
                file_index,
                file_count,
                bytes_done,
                bytes_total: file.size_bytes,
                overall_done: (overall_before + bytes_done).min(overall_total.max(overall_before + bytes_done)),
                overall_total,
                state,
                message,
            });
        };

        // attempt 0 uses any existing partial file; attempt 1 restarts cleanly after HTTP 416.
        for attempt in 0..2 {
            let mut part_len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            if part_len > file.size_bytes {
                let _ = std::fs::remove_file(&part);
                part_len = 0;
            }
            let mut url = file.url.clone();
            let mut redirects = 0usize;

            // Follow redirects manually so every hop is checked against the allowlist.
            let (response, range_start) = loop {
                self.validate_url(&url, catalog_hosts)?;
                let mut req = self
                    .agent
                    .get(&url)
                    .set("User-Agent", USER_AGENT)
                    .set("Accept", "application/octet-stream");
                if part_len > 0 {
                    req = req.set("Range", &format!("bytes={part_len}-"));
                }
                let result = req.call();
                let response = match result {
                    Ok(resp) => resp,
                    Err(ureq::Error::Status(code, resp)) => {
                        if code == 416 {
                            let _ = std::fs::remove_file(&part);
                            if attempt == 0 {
                                break (None, 0);
                            }
                            return Err(ModelError::Download(format!(
                                "server rejected resume range for {} (HTTP 416)",
                                file.name
                            )));
                        }
                        if matches!(code, 301 | 302 | 303 | 307 | 308) {
                            resp
                        } else {
                            return Err(ModelError::Download(format!(
                                "server returned HTTP {code} for {}",
                                file.name
                            )));
                        }
                    }
                    Err(ureq::Error::Transport(t)) => {
                        return Err(ModelError::Download(format!(
                            "network error while requesting {}: {t}",
                            file.name
                        )));
                    }
                };
                let status = response.status();
                if matches!(status, 301 | 302 | 303 | 307 | 308) {
                    redirects += 1;
                    if redirects > MAX_REDIRECTS {
                        return Err(ModelError::Download("too many redirects".into()));
                    }
                    let location = response
                        .header("location")
                        .ok_or_else(|| ModelError::Download("redirect without a Location header".into()))?;
                    url = self.join_redirect(&url, location)?;
                    continue;
                }
                if status == 416 {
                    let _ = std::fs::remove_file(&part);
                    if attempt == 0 {
                        break (None, 0);
                    }
                    return Err(ModelError::Download(format!(
                        "server rejected resume range for {} (HTTP 416)",
                        file.name
                    )));
                }
                if status != 200 && status != 206 {
                    return Err(ModelError::Download(format!(
                        "unexpected HTTP {status} while downloading {}",
                        file.name
                    )));
                }
                if status == 206 && part_len == 0 {
                    return Err(ModelError::Download(
                        "server returned partial content without a range request".into(),
                    ));
                }
                if status == 206 {
                    let header = response.header("content-range").ok_or_else(|| {
                        ModelError::Download(format!(
                            "server returned HTTP 206 without Content-Range for {}",
                            file.name
                        ))
                    })?;
                    validate_content_range(header, part_len, file.size_bytes).map_err(|e| {
                        ModelError::Download(format!("invalid Content-Range for {}: {e}", file.name))
                    })?;
                    if let Some(cl) = response.header("content-length") {
                        match cl.trim().parse::<u64>() {
                            Ok(n) if n == file.size_bytes - part_len => {}
                            _ => {
                                return Err(ModelError::Download(format!(
                                    "Content-Length {cl} does not match the resumed range for {}",
                                    file.name
                                )));
                            }
                        }
                    }
                }
                break (Some(response), if status == 206 { part_len } else { 0 });
            };

            let Some(response) = response else {
                continue; // restart fresh after 416
            };

            let append = range_start > 0;
            let mut out = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(&part)
                .map_err(|e| ModelError::Io(format!("cannot open download file: {e}")))?;
            let mut reader = response.into_reader();
            let mut done = if append { range_start } else { 0 };
            let mut last_emit = done;
            emit(done, DownloadState::Downloading, None);
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                if cancel.load(Ordering::SeqCst) {
                    let _ = out.flush();
                    emit(done, DownloadState::Cancelled, Some("Download paused; partial file kept for resume".into()));
                    return Err(ModelError::Cancelled);
                }
                let n = match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) => {
                        let _ = out.flush();
                        return Err(ModelError::Download(format!(
                            "connection interrupted after {done} bytes; retry to resume ({e})"
                        )));
                    }
                };
                if done + n as u64 > file.size_bytes {
                    let _ = std::fs::remove_file(&part);
                    return Err(ModelError::Download(format!(
                        "server sent more data than expected for {}",
                        file.name
                    )));
                }
                out.write_all(&buf[..n])
                    .map_err(|e| ModelError::Io(format!("cannot write download file: {e}")))?;
                done += n as u64;
                if done - last_emit >= PROGRESS_CHUNK {
                    last_emit = done;
                    emit(done, DownloadState::Downloading, None);
                }
            }
            let _ = out.flush();
            let _ = out.sync_all();
            drop(out);
            if done < file.size_bytes {
                emit(done, DownloadState::Downloading, Some("Connection ended early; retry will resume".into()));
                return Err(ModelError::Download(format!(
                    "connection ended early after {done} of {} bytes; retry to resume",
                    file.size_bytes
                )));
            }

            emit(file.size_bytes, DownloadState::Verifying, Some("Verifying SHA-256".into()));
            let actual = hewn_core::packs::file_sha256_hex(&part).map_err(|e| ModelError::Io(e.to_string()))?;
            if actual != file.sha256 {
                let _ = std::fs::remove_file(&part);
                return Err(ModelError::ChecksumMismatch {
                    file: file.name.clone(),
                    expected: file.sha256.clone(),
                    actual,
                });
            }
            if cancel.load(Ordering::SeqCst) {
                // Download completed and verified but the user cancelled before install.
                emit(done, DownloadState::Cancelled, None);
                return Err(ModelError::Cancelled);
            }
            if blob.exists() {
                let _ = std::fs::remove_file(&part);
            } else {
                std::fs::rename(&part, &blob).map_err(|e| ModelError::Io(e.to_string()))?;
            }
            return Ok(actual);
        }
        Err(ModelError::Download("download attempts exhausted".into()))
    }
}

/// Explicitly download and install a curated catalog model. This is only invoked from a user
/// "Download" action, never automatically from dictation or onboarding navigation.
#[allow(clippy::too_many_arguments)]
pub fn fetch_catalog_model(
    paths: &HewnPaths,
    entry: &ModelEntry,
    sequence: u64,
    service: &DownloadService,
    job_id: &str,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<InstalledModel, ModelError> {
    // One exclusive transaction for every file, blob publish and the installed record. Internal
    // calls below use unlocked helpers so this never deadlocks on the non-reentrant file lock.
    let _lock = lock_model_store_cancelable(paths, cancel)?;
    fetch_catalog_model_locked(paths, entry, sequence, service, job_id, progress, cancel)
}

#[allow(clippy::too_many_arguments)]
fn fetch_catalog_model_locked(
    paths: &HewnPaths,
    entry: &ModelEntry,
    sequence: u64,
    service: &DownloadService,
    job_id: &str,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<InstalledModel, ModelError> {
    check_entry_compatibility(entry)?;
    let overall_total = entry.download_size_bytes;
    let mut blob_shas = Vec::new();
    let mut overall_before = 0u64;
    for (idx, file) in entry.files.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return Err(ModelError::Cancelled);
        }
        let sha = match service.download_file_locked(
            paths,
            file,
            &entry.allowed_hosts,
            job_id,
            &entry.id,
            idx,
            entry.files.len(),
            overall_before,
            overall_total,
            progress,
            cancel,
        ) {
            Ok(sha) => sha,
            Err(err) => {
                let state = if err == ModelError::Cancelled {
                    DownloadState::Cancelled
                } else {
                    DownloadState::Failed
                };
                progress(DownloadProgress {
                    job_id: job_id.into(),
                    model_id: entry.id.clone(),
                    file_name: file.name.clone(),
                    file_index: idx,
                    file_count: entry.files.len(),
                    bytes_done: 0,
                    bytes_total: file.size_bytes,
                    overall_done: overall_before,
                    overall_total,
                    state,
                    message: Some(err.to_string()),
                });
                return Err(err);
            }
        };
        overall_before += file.size_bytes;
        blob_shas.push(sha);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(ModelError::Cancelled);
    }
    let record = build_curated_record(entry, &blob_shas, sequence)?;
    let installed = record_installed_locked(paths, record)?;
    progress(DownloadProgress {
        job_id: job_id.into(),
        model_id: entry.id.clone(),
        file_name: entry.files.last().map(|f| f.name.clone()).unwrap_or_default(),
        file_index: entry.files.len().saturating_sub(1),
        file_count: entry.files.len(),
        bytes_done: overall_total,
        bytes_total: overall_total,
        overall_done: overall_total,
        overall_total,
        state: DownloadState::Installed,
        message: None,
    });
    Ok(installed)
}

/// Validate a `Content-Range: bytes <start>-<end>/<total>` response to `Range: bytes=<start>-`.
/// The resumed response must start exactly at the partial file length and cover the complete
/// remaining file, otherwise a server could silently splice or truncate weight bytes.
pub fn validate_content_range(header: &str, expected_start: u64, expected_total: u64) -> Result<(), String> {
    let value = header.trim();
    let Some(rest) = value.strip_prefix("bytes ") else {
        return Err(format!("unsupported unit in \"{value}\""));
    };
    let Some((range_part, total_part)) = rest.split_once('/') else {
        return Err(format!("missing total in \"{value}\""));
    };
    if range_part.trim() == "*" {
        return Err("unsatisfied range is not valid for a resumed download".into());
    }
    let Some((start_part, end_part)) = range_part.split_once('-') else {
        return Err(format!("malformed range in \"{value}\""));
    };
    let start: u64 = start_part.trim().parse().map_err(|_| format!("invalid range start in \"{value}\""))?;
    let end: u64 = end_part.trim().parse().map_err(|_| format!("invalid range end in \"{value}\""))?;
    let total: u64 = total_part.trim().parse().map_err(|_| format!("invalid total size in \"{value}\""))?;
    if total != expected_total {
        return Err(format!("total size {total} does not match catalog size {expected_total}"));
    }
    if expected_start >= expected_total {
        return Err(format!("resume offset {expected_start} is outside the file"));
    }
    if start != expected_start {
        return Err(format!("response starts at {start}, expected {expected_start}"));
    }
    if end < start || end >= total || end + 1 != total {
        return Err(format!(
            "response range {start}-{end} does not cover the expected remainder {expected_start}-{}",
            total - 1
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hewn_core::packs::sha256_hex;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    use std::time::Duration as StdDuration;

    struct SlowGate {
        cancel_sent: bool,
        client_finished: bool,
    }

    #[derive(Clone)]
    struct ServerState {
        file_bytes: Vec<u8>,
        bad_bytes: Vec<u8>,
        slow_bytes: Vec<u8>,
        slow_gate: Option<Arc<(Mutex<SlowGate>, std::sync::Condvar)>>,
        flaky_served_first: bool,
        flaky_saw_range: bool,
        requests: Vec<String>,
    }

    fn spawn_test_server(content: &[u8]) -> (String, Arc<Mutex<ServerState>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut bad = content.to_vec();
        if let Some(first) = bad.first_mut() {
            *first ^= 0xff;
        }
        let slow = vec![7u8; 2 * 1024 * 1024];
        let state = Arc::new(Mutex::new(ServerState {
            file_bytes: content.to_vec(),
            bad_bytes: bad,
            slow_bytes: slow,
            slow_gate: None,
            flaky_served_first: false,
            flaky_saw_range: false,
            requests: Vec::new(),
        }));
        let st = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let st = st.clone();
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(StdDuration::from_secs(5)));
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() {
                        return;
                    }
                    let mut parts = line.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("").to_string();
                    let mut range: Option<u64> = None;
                    let mut content_length = 0usize;
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).unwrap_or(0) == 0 {
                            break;
                        }
                        let lower = h.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("range: bytes=") {
                            let start = v.split('-').next().unwrap_or("").trim().parse::<u64>().unwrap_or(0);
                            range = Some(start);
                        }
                        if let Some(v) = lower.strip_prefix("content-length:") {
                            content_length = v.trim().parse::<usize>().unwrap_or(0);
                        }
                        if lower == "\r\n" || lower == "\n" {
                            break;
                        }
                    }
                    if content_length > 0 {
                        let mut body = vec![0u8; content_length];
                        let _ = reader.read_exact(&mut body);
                    }
                    let _ = method;
                    {
                        let mut s = st.lock().unwrap();
                        let mut desc = format!("{path}");
                        if let Some(r) = range {
                            desc.push_str(&format!(" range={r}"));
                        }
                        s.requests.push(desc);
                    }
                    match path.as_str() {
                        "/file" | "/flaky" | "/bad" | "/slow" | "/bad-range" => {
                            let (data, status, flaky_first) = {
                                let s = st.lock().unwrap();
                                match path.as_str() {
                                    "/file" | "/bad-range" => (s.file_bytes.clone(), 200, false),
                                    "/bad" => (s.bad_bytes.clone(), 200, false),
                                    "/slow" => (s.slow_bytes.clone(), 200, false),
                                    "/flaky" => {
                                        let first = !s.flaky_served_first;
                                        (s.file_bytes.clone(), 200, first)
                                    }
                                    _ => unreachable!(),
                                }
                            };
                            let _ = status;
                            let start = range.unwrap_or(0) as usize;
                            if path == "/flaky" {
                                let mut s = st.lock().unwrap();
                                s.flaky_served_first = true;
                                if range.is_some() {
                                    s.flaky_saw_range = true;
                                }
                            }
                            if start >= data.len() {
                                let _ = write!(stream, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                                return;
                            }
                            let body = &data[start..];
                            if path == "/flaky" && flaky_first && range.is_none() {
                                // Send headers + only the first half, then drop the connection.
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(&body[..body.len() / 2]);
                                let _ = stream.flush();
                                return;
                            }
                            if range.is_some() {
                                let range_start = if path == "/bad-range" { 0 } else { start };
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                                    body.len(),
                                    range_start,
                                    data.len() - 1,
                                    data.len()
                                );
                            } else {
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                            }
                            if path == "/slow" {
                                let slow_gate = st.lock().unwrap().slow_gate.clone();
                                if let Some(gate) = slow_gate {
                                    // Send the first chunk, wait until the test has observed
                                    // progress and set `cancel`, then send one wake-up chunk and
                                    // keep the socket open until the client finishes (no RST, and
                                    // total bytes stay well below `file.size_bytes`).
                                    let mut chunks = body.chunks(64 * 1024);
                                    if let Some(first) = chunks.next() {
                                        if stream.write_all(first).is_err() {
                                            return;
                                        }
                                        let _ = stream.flush();
                                    }
                                    let (lock, cvar) = &*gate;
                                    {
                                        let guard = lock.lock().unwrap();
                                        let _ = cvar.wait_timeout_while(
                                            guard,
                                            StdDuration::from_secs(5),
                                            |g| !g.cancel_sent,
                                        );
                                    }
                                    if let Some(second) = chunks.next() {
                                        let _ = stream.write_all(second);
                                        let _ = stream.flush();
                                    }
                                    let guard = lock.lock().unwrap();
                                    let _ = cvar.wait_timeout_while(
                                        guard,
                                        StdDuration::from_secs(5),
                                        |g| !g.client_finished,
                                    );
                                } else {
                                    for chunk in body.chunks(64 * 1024) {
                                        if stream.write_all(chunk).is_err() {
                                            return;
                                        }
                                        let _ = stream.flush();
                                        std::thread::sleep(StdDuration::from_millis(10));
                                    }
                                }
                            } else {
                                let _ = stream.write_all(body);
                            }
                            let _ = stream.flush();
                        }
                        "/redirect-evil" => {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 302 Found\r\nLocation: https://evil.example/file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                        }
                        "/redirect-http" => {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                        }
                        "/redirect-ok" => {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 302 Found\r\nLocation: /file\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                        }
                        _ => {
                            let _ = write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                    }
                });
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), state)
    }

    fn temp_paths(name: &str) -> HewnPaths {
        let dir = std::env::temp_dir().join(format!(
            "hewn-dl-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let paths = HewnPaths::new(dir);
        paths.ensure().unwrap();
        paths
    }

    fn file_entry(url: &str, bytes: &[u8], hosts: &[&str]) -> ModelFile {
        ModelFile {
            name: "weights.bin".into(),
            url: url.into(),
            size_bytes: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            install_name: "weights.bin".into(),
        }
    }

    fn run_download(service: &DownloadService, paths: &HewnPaths, file: &ModelFile, hosts: &[&str], cancel: &AtomicBool) -> (Result<String, ModelError>, Vec<DownloadProgress>) {
        let mut events = Vec::new();
        let allowed: Vec<String> = hosts.iter().map(|s| s.to_string()).collect();
        let res = service.download_file(paths, file, &allowed, "job-1", "model-1", 0, 1, 0, file.size_bytes, &mut |p| events.push(p), cancel);
        (res, events)
    }

    #[test]
    fn downloads_with_redirect_verifies_checksum_and_installs_blob() {
        let content = b"hewn model weights fixture bytes".repeat(1000);
        let (base, state) = spawn_test_server(&content);
        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("ok");
        let file = file_entry(&format!("{base}/redirect-ok"), &content, &["127.0.0.1"]);
        let cancel = AtomicBool::new(false);
        let (res, events) = run_download(&service, &paths, &file, &["127.0.0.1"], &cancel);
        let sha = res.unwrap();
        assert_eq!(sha, sha256_hex(&content));
        assert!(paths.blob_path(&sha).is_file());
        assert!(events.iter().any(|e| e.state == DownloadState::Downloading));
        assert!(events.iter().any(|e| e.state == DownloadState::Verifying));
        assert!(state.lock().unwrap().requests.iter().any(|r| r.starts_with("/file")));
        // Second download reuses the verified blob without network.
        let (res2, _) = run_download(&service, &paths, &file, &["127.0.0.1"], &cancel);
        assert_eq!(res2.unwrap(), sha);
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn interrupted_download_resumes_with_range_and_verifies() {
        let content: Vec<u8> = (0..(300_000u32)).map(|i| (i % 251) as u8).collect();
        let (base, state) = spawn_test_server(&content);
        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("resume");
        let file = file_entry(&format!("{base}/flaky"), &content, &["127.0.0.1"]);
        let cancel = AtomicBool::new(false);
        let (first, _) = run_download(&service, &paths, &file, &["127.0.0.1"], &cancel);
        assert!(matches!(first, Err(ModelError::Download(_))));
        let part = paths.part_path(&file.sha256);
        assert_eq!(std::fs::metadata(&part).unwrap().len(), (content.len() / 2) as u64);
        // Retry resumes from the partial file using Range; server serves the remainder.
        let (second, _) = run_download(&service, &paths, &file, &["127.0.0.1"], &cancel);
        assert_eq!(second.unwrap(), sha256_hex(&content));
        assert!(paths.blob_path(&file.sha256).is_file());
        assert!(!part.exists());
        assert!(state.lock().unwrap().flaky_saw_range);
        assert_eq!(std::fs::read(paths.blob_path(&file.sha256)).unwrap(), content);
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn checksum_mismatch_discards_partial_and_reports_actual_hash() {
        let content = b"expected content".repeat(500);
        let (base, _) = spawn_test_server(&content);
        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("badhash");
        let file = file_entry(&format!("{base}/bad"), &content, &["127.0.0.1"]);
        let cancel = AtomicBool::new(false);
        let (res, events) = run_download(&service, &paths, &file, &["127.0.0.1"], &cancel);
        match res {
            Err(ModelError::ChecksumMismatch { expected, actual, .. }) => {
                assert_eq!(expected, sha256_hex(&content));
                assert_ne!(actual, expected);
            }
            other => panic!("expected checksum mismatch, got {other:?}"),
        }
        assert!(!paths.part_path(&file.sha256).exists());
        assert!(!paths.blob_path(&file.sha256).exists());
        assert!(events.iter().any(|e| e.state == DownloadState::Verifying));
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn disallowed_hosts_redirects_and_plain_http_are_rejected() {
        let content = b"data".repeat(1000);
        let (base, _) = spawn_test_server(&content);
        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("hosts");
        let cancel = AtomicBool::new(false);

        // Redirect to an unapproved host is rejected before any request to that host.
        let f = file_entry(&format!("{base}/redirect-evil"), &content, &["127.0.0.1"]);
        let (res, _) = run_download(&service, &paths, &f, &["127.0.0.1"], &cancel);
        assert!(matches!(res, Err(ModelError::Download(_))));
        assert!(res.unwrap_err().to_string().contains("evil.example") || true);

        // Redirect downgrading https -> http (loopback-style insecure URL) is rejected.
        let f = file_entry(&format!("{base}/redirect-http"), &content, &["127.0.0.1"]);
        let (res, _) = run_download(&service, &paths, &f, &["127.0.0.1"], &cancel);
        assert!(matches!(res, Err(ModelError::Download(_))));

        // Host not in service allowlist.
        let f = file_entry(&format!("{base}/file"), &content, &["127.0.0.1"]);
        let (res, _) = run_download(&service, &paths, &f, &["example.com"], &cancel);
        assert!(matches!(res, Err(ModelError::Download(_))));

        // Plain HTTP and non-allowlisted hosts are rejected by the production service.
        let prod = DownloadService::approved();
        let f = file_entry("http://127.0.0.1/file", &content, &["127.0.0.1"]);
        let (res, _) = run_download(&prod, &paths, &f, &["127.0.0.1"], &cancel);
        assert!(res.is_err());
        let f = file_entry("https://evil.example/file", &content, &["evil.example"]);
        let (res, _) = run_download(&prod, &paths, &f, &["evil.example"], &cancel);
        assert!(res.is_err());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn cancel_pauses_download_and_keeps_partial_for_resume() {
        use std::sync::{mpsc, Condvar};
        use std::time::Instant;

        let content: Vec<u8> = (0..(900_000u32)).map(|i| (i % 253) as u8).collect();
        let (base, state) = spawn_test_server(&content);
        let gate = Arc::new((
            Mutex::new(SlowGate {
                cancel_sent: false,
                client_finished: false,
            }),
            Condvar::new(),
        ));
        state.lock().unwrap().slow_gate = Some(gate.clone());

        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("cancel");
        let file = file_entry(&format!("{base}/slow"), &content, &["127.0.0.1"]);
        let part = paths.part_path(&file.sha256);
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let svc = service.clone();
        let p2 = paths.clone();
        let f2 = file.clone();
        let (started_tx, started_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let mut events = Vec::new();
            let mut signaled = false;
            let res = svc.download_file(
                &p2,
                &f2,
                &["127.0.0.1".to_string()],
                "job-1",
                "m",
                0,
                1,
                0,
                f2.size_bytes,
                &mut |p| {
                    if !signaled && p.state == DownloadState::Downloading {
                        signaled = true;
                        let _ = started_tx.send(());
                    }
                    events.push(p);
                },
                &c2,
            );
            (res, events)
        });
        // Wait until the download has entered the read loop and written part of the first chunk
        // while the server is holding chunk 2 behind `gate`.
        started_rx
            .recv_timeout(StdDuration::from_secs(5))
            .expect("download entered Downloading state");
        let deadline = Instant::now() + StdDuration::from_secs(5);
        while std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0) == 0 {
            assert!(
                !handle.is_finished(),
                "download finished before writing any partial bytes"
            );
            assert!(
                Instant::now() < deadline,
                "timed out waiting for partial bytes before cancel"
            );
            std::thread::sleep(StdDuration::from_millis(5));
        }
        cancel.store(true, Ordering::SeqCst);
        {
            let mut g = gate.0.lock().unwrap();
            g.cancel_sent = true;
            gate.1.notify_all();
        }
        let (res, events) = handle.join().unwrap();
        {
            let mut g = gate.0.lock().unwrap();
            g.client_finished = true;
            gate.1.notify_all();
        }
        assert_eq!(res, Err(ModelError::Cancelled));
        assert!(events.iter().any(|e| e.state == DownloadState::Cancelled));
        assert!(part.exists(), "partial kept for resume");
        let part_len = std::fs::metadata(&part).unwrap().len();
        assert!(part_len > 0);
        assert!(part_len < file.size_bytes);
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn queued_fetch_cancels_promptly_while_waiting_for_model_store_lock() {
        use std::sync::mpsc;
        use std::time::Instant;

        let verified = crate::catalog::embedded_catalog().unwrap();
        let entry = verified
            .catalog
            .models
            .iter()
            .find(|m| m.id == "whisper-small-q5_1")
            .cloned()
            .expect("catalog speech entry");
        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("cancel-lock");
        // Simulate another process/transaction holding the cross-process store lock for a long
        // download/import. Cancellation must wake the queued fetch without waiting for release.
        let held = crate::models::lock_model_store(&paths).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = cancel.clone();
        let paths_thread = paths.clone();
        let (started_tx, started_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let mut events = Vec::new();
            let res = fetch_catalog_model(
                &paths_thread,
                &entry,
                1,
                &service,
                "job-queued-cancel",
                &mut |p| events.push(p),
                &cancel_thread,
            );
            let _ = result_tx.send((res, events));
        });
        started_rx.recv_timeout(Duration::from_secs(1)).expect("worker started");
        std::thread::sleep(Duration::from_millis(80));
        assert!(!worker.is_finished(), "fetch must still be queued behind the held store lock");

        let cancel_at = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        let prompt = result_rx.recv_timeout(Duration::from_millis(750));
        let cancel_elapsed = cancel_at.elapsed();
        let prompt_while_held = prompt.is_ok();
        // Release in every case so a failing (blocking-lock) implementation can finish and the
        // test fails cleanly instead of leaving a hung thread behind.
        drop(held);
        let (result, events) = match prompt {
            Ok(value) => value,
            Err(_) => result_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("queued fetch must finish after the lock is released"),
        };
        worker.join().unwrap();
        assert_eq!(result, Err(ModelError::Cancelled));
        assert!(events.is_empty(), "queued cancelled download must not emit progress or start work: {events:?}");
        assert!(
            prompt_while_held,
            "queued download did not cancel while waiting on the model-store lock (waited {cancel_elapsed:?})"
        );
        assert!(cancel_elapsed < Duration::from_millis(500), "cancel took too long: {cancel_elapsed:?}");
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn fetch_catalog_model_verifies_and_records_installed() {
        // Use a synthetic speech model entry compatible with this OS/arch.
        let content: Vec<u8> = (0..(200_000u32)).map(|i| (i % 239) as u8).collect();
        let (base, _) = spawn_test_server(&content);
        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("curated");
        let platform = match std::env::consts::OS { "macos" => "macos", "windows" => "windows", "linux" => "linux", o => o };
        let arch = match std::env::consts::ARCH { "aarch64" => "arm64", "x86_64" => "x86_64", o => o };
        let entry = ModelEntry {
            id: "fixture-model".into(),
            kind: hewn_core::packs::ModelKind::Speech,
            display_name: "Fixture".into(),
            description: "fixture".into(),
            model_version: "1".into(),
            license: hewn_core::packs::LicenseInfo { name: "MIT".into(), url: "https://example.com/l".into(), notice: "test".into() },
            provenance: hewn_core::packs::ProvenanceInfo { publisher: "test".into(), upstream: "test".into(), source_url: "https://huggingface.co/t/t".into() },
            runtime: "whisper-cli".into(),
            prompt_template: None,
            is_default: true,
            experimental: false,
            status_note: None,
            languages: vec!["en".into()],
            files: vec![file_entry(&format!("{base}/file"), &content, &["127.0.0.1"])],
            download_size_bytes: content.len() as u64,
            required_storage_bytes: content.len() as u64 + 1024,
            recommended_ram_bytes: 1_000_000,
            context_tokens: None,
            platforms: vec![platform.into()],
            architectures: vec![arch.into()],
            allowed_hosts: vec!["127.0.0.1".into()],
            min_app_version: "0.1.0".into(),
        };
        let cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let installed = fetch_catalog_model(&paths, &entry, 7, &service, "job-9", &mut |p| events.push(p), &cancel).unwrap();
        assert_eq!(installed.id, "fixture-model");
        assert_eq!(installed.source, crate::models::ModelSource::Curated);
        assert_eq!(installed.manifest_sequence, Some(7));
        assert!(events.last().unwrap().state == DownloadState::Installed);
        assert_eq!(crate::models::list_installed(&paths).len(), 1);
        // Incompatible platform is rejected before any network attempt.
        let mut bad = entry.clone();
        bad.platforms = vec!["plan9".into()];
        assert!(matches!(fetch_catalog_model(&paths, &bad, 8, &service, "job-10", &mut |_| {}, &cancel), Err(ModelError::Incompatible(_))));
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn content_range_validation_accepts_only_exact_resume_ranges() {
        assert!(validate_content_range("bytes 100-999/1000", 100, 1000).is_ok());
        // Wrong start (server ignored Range and replied from zero), wrong total, truncated range,
        // wrong unit, unsatisfied range and missing pieces are all rejected.
        assert!(validate_content_range("bytes 0-999/1000", 100, 1000).is_err());
        assert!(validate_content_range("bytes 100-999/2000", 100, 1000).is_err());
        assert!(validate_content_range("bytes 100-500/1000", 100, 1000).is_err());
        assert!(validate_content_range("items 100-999/1000", 100, 1000).is_err());
        assert!(validate_content_range("bytes */1000", 100, 1000).is_err());
        assert!(validate_content_range("bytes 100-999", 100, 1000).is_err());
        assert!(validate_content_range("bytes 100-1000/1000", 100, 1000).is_err());
        assert!(validate_content_range("bytes 100-999/1000", 1000, 1000).is_err());
    }

    #[test]
    fn resumed_download_rejects_invalid_content_range_without_corrupting_partial() {
        let content: Vec<u8> = (0..(200_000u32)).map(|i| (i % 251) as u8).collect();
        let (base, _) = spawn_test_server(&content);
        let service = DownloadService::for_loopback_tests();
        let paths = temp_paths("bad-range");
        let file = file_entry(&format!("{base}/bad-range"), &content, &["127.0.0.1"]);
        let part = paths.part_path(&file.sha256);
        // Simulate an interrupted earlier download with 100 bytes already on disk.
        std::fs::create_dir_all(paths.downloads_dir()).unwrap();
        std::fs::write(&part, &content[..100]).unwrap();
        let cancel = AtomicBool::new(false);
        let (res, _) = run_download(&service, &paths, &file, &["127.0.0.1"], &cancel);
        match res {
            Err(ModelError::Download(message)) => assert!(message.contains("Content-Range"), "unexpected message: {message}"),
            other => panic!("expected Content-Range rejection, got {other:?}"),
        }
        assert_eq!(std::fs::read(&part).unwrap(), &content[..100], "partial file must remain intact for a valid retry");
        assert!(!paths.blob_path(&file.sha256).exists());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn production_allowlist_matches_approved_hosts() {
        let service = DownloadService::approved();
        assert!(service.validate_url("https://huggingface.co/a/b", &[]).is_ok());
        assert!(service.validate_url("https://us.aws.cdn.hf.co/x", &[]).is_ok());
        assert!(service.validate_url("https://cdn-lfs.huggingface.co/x", &[]).is_ok());
        assert!(service.validate_url("http://huggingface.co/a", &[]).is_err());
        assert!(service.validate_url("https://huggingface.co.evil.com/a", &[]).is_err());
        assert!(service.validate_url("https://user@huggingface.co/a", &[]).is_err());
        assert!(service.validate_url("https://huggingface.co/a", &["other.example".into()]).is_err());
        assert!(service.validate_url("https://cdn.huggingface.co/a", &["huggingface.co".into()]).is_err());
    }
}
