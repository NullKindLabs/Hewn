use std::path::{Path, PathBuf};

/// File-system layout for Afterquill's local data. All user data stays under this root; nothing here
/// is uploaded anywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HewnPaths {
    pub root: PathBuf,
}

pub const BUNDLE_ID: &str = "dev.nullkind.hewn";

impl HewnPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `HEWN_DATA_DIR` overrides the location (used by tests and the CLI). Otherwise:
    /// - macOS: `~/Library/Application Support/dev.nullkind.hewn`
    /// - Windows: `%APPDATA%\dev.nullkind.hewn`
    /// - Linux: `$XDG_DATA_HOME/dev.nullkind.hewn` or `~/.local/share/dev.nullkind.hewn`
    pub fn default_root() -> PathBuf {
        if let Some(dir) = std::env::var_os("HEWN_DATA_DIR") {
            if !dir.is_empty() {
                return PathBuf::from(dir);
            }
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        {
            if let Some(home) = home {
                return home.join("Library/Application Support").join(BUNDLE_ID);
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Some(appdata) = std::env::var_os("APPDATA") {
                return PathBuf::from(appdata).join(BUNDLE_ID);
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
                if !xdg.is_empty() {
                    return PathBuf::from(xdg).join(BUNDLE_ID);
                }
            }
            if let Some(home) = home {
                return home.join(".local/share").join(BUNDLE_ID);
            }
        }
        std::env::temp_dir().join(BUNDLE_ID)
    }

    pub fn default_paths() -> Self {
        Self::new(Self::default_root())
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for dir in [
            self.root.clone(),
            self.settings_dir(),
            self.installed_dir(),
            self.previous_dir(),
            self.blobs_dir(),
            self.downloads_dir(),
            self.tmp_dir(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(self.tmp_dir(), std::fs::Permissions::from_mode(0o700));
            if self.logs_dir().is_dir() {
                let _ = std::fs::set_permissions(self.logs_dir(), std::fs::Permissions::from_mode(0o700));
            }
        }
        Ok(())
    }

    pub fn settings_dir(&self) -> PathBuf {
        self.root.join("settings")
    }
    pub fn installed_dir(&self) -> PathBuf {
        self.root.join("models/installed")
    }
    pub fn previous_dir(&self) -> PathBuf {
        self.root.join("models/previous")
    }
    pub fn blobs_dir(&self) -> PathBuf {
        self.root.join("models/blobs/sha256")
    }
    pub fn downloads_dir(&self) -> PathBuf {
        self.root.join("models/downloads")
    }
    pub fn tmp_dir(&self) -> PathBuf {
        self.root.join("tmp")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn preferences_file(&self) -> PathBuf {
        self.settings_dir().join("preferences.json")
    }
    pub fn overrides_file(&self) -> PathBuf {
        self.settings_dir().join("app_overrides.json")
    }
    pub fn app_settings_file(&self) -> PathBuf {
        self.settings_dir().join("app_settings.json")
    }
    pub fn glossary_file(&self) -> PathBuf {
        self.settings_dir().join("glossary.json")
    }
    pub fn history_file(&self) -> PathBuf {
        self.settings_dir().join("history.json")
    }

    pub fn blob_path(&self, sha256_hex: &str) -> PathBuf {
        self.blobs_dir().join(sha256_hex)
    }

    pub fn installed_record_path(&self, model_id: &str) -> Result<PathBuf, String> {
        Ok(self.installed_dir().join(format!("{}.json", safe_model_id(model_id)?)))
    }

    pub fn previous_record_path(&self, model_id: &str) -> Result<PathBuf, String> {
        Ok(self.previous_dir().join(format!("{}.json", safe_model_id(model_id)?)))
    }

    pub fn part_path(&self, sha256_hex: &str) -> PathBuf {
        self.downloads_dir().join(format!("{sha256_hex}.part"))
    }

    /// Exclusive advisory lock file guarding every model-store transaction across processes
    /// (CLI and the desktop app share this data root).
    pub fn model_store_lock_path(&self) -> PathBuf {
        self.root.join("models/.store.lock")
    }

    pub fn root_display(&self) -> String {
        self.root.display().to_string()
    }
}

/// Model identifiers are used in file names; accept only a conservative alphabet.
pub fn safe_model_id(model_id: &str) -> Result<&str, String> {
    let ok = !model_id.is_empty()
        && model_id.len() <= 96
        && model_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !model_id.starts_with('.')
        && !model_id.contains("..");
    if ok {
        Ok(model_id)
    } else {
        Err(format!("invalid model id: {model_id:?}"))
    }
}

/// Human-readable path for showing the user where local data lives.
pub fn display_path(path: &Path) -> String {
    path.display().to_string()
}
