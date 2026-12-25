//! Private temporary file helpers for worker inputs. Prompt text and captured audio are written
//! to short-lived files that are deleted on drop, including cancellation and error paths.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Creates a collision-resistant path name in `dir` with `prefix` and optional extension.
pub fn unique_temp_path(dir: &Path, prefix: &str, extension: Option<&str>) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut name = format!("{prefix}-{}-{nanos}-{counter}", std::process::id());
    if let Some(ext) = extension {
        name.push('.');
        name.push_str(ext);
    }
    dir.join(name)
}

/// RAII guard that removes its file when dropped. Used for temporary ASR WAVs and rewrite prompts
/// so cancelled, timed-out or failed jobs do not leave transcript/audio material behind.
#[derive(Debug)]
pub struct TempGuard {
    path: PathBuf,
    armed: bool,
}

impl TempGuard {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), armed: true }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Keep the file when the guard drops. Used after an internal partial-write guard transfers
    /// cleanup responsibility to the caller once the write has completed successfully.
    pub fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Write `bytes` to a new private file (mode 0600 on Unix) and return a guard that deletes it.
/// `create_new(true)` prevents following a pre-existing symlink at the temporary path.
pub fn write_private(
    dir: &Path,
    prefix: &str,
    extension: Option<&str>,
    bytes: &[u8],
) -> io::Result<(TempGuard, PathBuf)> {
    fs::create_dir_all(dir)?;
    let path = unique_temp_path(dir, prefix, extension);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    let guard = TempGuard::new(path.clone());
    file.write_all(bytes)?;
    file.flush()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok((guard, path))
}

/// Remove stale temporary worker files left by an earlier crash or forced termination. Call only
/// when no capture or worker job is active (for example at app startup).
pub fn cleanup_stale_files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // `hewn-rec-` is the macOS app's recording, `window-` a piece of a long recording.
        let is_ours = ["capture-", "hewn-rec-", "window-", "prompt-", "import-"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        if !is_ours {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_file() || meta.file_type().is_symlink() {
            if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hewn-temp-test-{name}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn private_prompt_file_is_owner_only_and_removed_on_drop() {
        let dir = temp_dir("prompt");
        let path;
        {
            let (_guard, p) = write_private(&dir, "prompt", Some("txt"), b"secret transcript").unwrap();
            path = p;
            assert_eq!(fs::read(&path).unwrap(), b"secret transcript");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            }
        }
        assert!(!path.exists(), "prompt file must be removed when the guard drops");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_worker_files_are_cleaned_without_touching_other_files() {
        let dir = temp_dir("cleanup");
        fs::write(dir.join("capture-old.wav"), b"audio").unwrap();
        fs::write(dir.join("hewn-rec-old.wav"), b"audio").unwrap();
        fs::write(dir.join("window-old.wav"), b"audio").unwrap();
        fs::write(dir.join("prompt-old.txt"), b"prompt").unwrap();
        fs::write(dir.join("import-old.tmp"), b"partial").unwrap();
        fs::write(dir.join("keep.txt"), b"user file").unwrap();
        let removed = cleanup_stale_files(&dir);
        assert_eq!(removed, 5);
        assert!(!dir.join("capture-old.wav").exists());
        assert!(!dir.join("hewn-rec-old.wav").exists());
        assert!(!dir.join("window-old.wav").exists());
        assert!(!dir.join("prompt-old.txt").exists());
        assert!(!dir.join("import-old.tmp").exists());
        assert!(dir.join("keep.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_guard_removes_only_while_armed_and_disarm_keeps_file() {
        let dir = temp_dir("disarm");
        let removed_path = dir.join("armed.tmp");
        fs::write(&removed_path, b"partial").unwrap();
        {
            let _guard = TempGuard::new(&removed_path);
        }
        assert!(!removed_path.exists(), "armed guard removes partial files");

        let kept_path = dir.join("disarmed.tmp");
        fs::write(&kept_path, b"complete").unwrap();
        TempGuard::new(&kept_path).disarm();
        assert_eq!(fs::read(&kept_path).unwrap(), b"complete");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_paths_do_not_collide() {
        let dir = temp_dir("unique");
        let a = unique_temp_path(&dir, "capture", Some("wav"));
        let b = unique_temp_path(&dir, "capture", Some("wav"));
        assert_ne!(a, b);
        assert_eq!(a.extension().and_then(|e| e.to_str()), Some("wav"));
        let _ = fs::remove_dir_all(&dir);
    }
}
