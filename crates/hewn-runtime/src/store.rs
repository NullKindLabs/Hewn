//! Local settings persistence: atomic JSON writes, versioned preferences, per-app overrides,
//! app settings, glossaries and opt-in history. All files remain under `HewnPaths::root`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use hewn_core::glossary::{Glossary, GlossaryError};
use hewn_core::prefs::{
    AppOverride, AppOverrideMap, AppSettings, GlobalPreferences, PrefsError,
    CURRENT_APP_SETTINGS_SCHEMA, CURRENT_PREFS_SCHEMA,
};
use hewn_core::ScriptPreference;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::paths::HewnPaths;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("local storage error: {0}")]
    Io(#[from] std::io::Error),
    #[error("settings file is invalid: {0}")]
    Json(String),
    #[error(transparent)]
    Preferences(#[from] PrefsError),
    #[error(transparent)]
    Glossary(#[from] GlossaryError),
    #[error("app override is invalid: {0}")]
    InvalidOverride(String),
    #[error("unsupported app settings schema {0}")]
    UnsupportedSchema(u32),
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Atomic write: write a sibling temporary file, fsync, then rename over the destination.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}-{nanos}", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    #[cfg(windows)]
    {
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
    }
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn read_to_string_if_exists(path: &Path) -> Result<Option<String>, StoreError> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::Io(e)),
    }
}

pub fn load_preferences(paths: &HewnPaths) -> Result<GlobalPreferences, StoreError> {
    match read_to_string_if_exists(&paths.preferences_file())? {
        Some(raw) => Ok(GlobalPreferences::from_json_str(&raw)?),
        None => Ok(GlobalPreferences::default()),
    }
}

pub fn save_preferences(paths: &HewnPaths, prefs: &GlobalPreferences) -> Result<(), StoreError> {
    paths.ensure()?;
    if prefs.schema_version != CURRENT_PREFS_SCHEMA {
        return Err(StoreError::InvalidOverride(format!(
            "preferences schemaVersion must be {CURRENT_PREFS_SCHEMA}"
        )));
    }
    atomic_write(
        &paths.preferences_file(),
        prefs.to_json_string().as_bytes(),
    )?;
    Ok(())
}

const OVERRIDES_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverridesFile {
    schema_version: u32,
    overrides: AppOverrideMap,
}

pub fn load_overrides(paths: &HewnPaths) -> Result<AppOverrideMap, StoreError> {
    match read_to_string_if_exists(&paths.overrides_file())? {
        None => Ok(BTreeMap::new()),
        Some(raw) => {
            let file: OverridesFile =
                serde_json::from_str(&raw).map_err(|e| StoreError::Json(e.to_string()))?;
            if file.schema_version > OVERRIDES_SCHEMA {
                return Err(StoreError::UnsupportedSchema(file.schema_version));
            }
            Ok(file.overrides)
        }
    }
}

pub fn save_overrides(paths: &HewnPaths, overrides: &AppOverrideMap) -> Result<(), StoreError> {
    paths.ensure()?;
    let file = OverridesFile {
        schema_version: OVERRIDES_SCHEMA,
        overrides: overrides.clone(),
    };
    let raw = serde_json::to_string_pretty(&file).map_err(|e| StoreError::Json(e.to_string()))?;
    atomic_write(&paths.overrides_file(), raw.as_bytes())?;
    Ok(())
}

/// Set or clear a per-app override. Empty overrides remove the entry.
pub fn set_app_override(
    paths: &HewnPaths,
    app_id: &str,
    app_name: Option<String>,
    values: hewn_core::prefs::PreferenceOverride,
) -> Result<AppOverrideMap, StoreError> {
    let app_id = app_id.trim();
    if app_id.is_empty() || app_id.len() > 255 || app_id.chars().any(|c| c.is_control()) {
        return Err(StoreError::InvalidOverride(
            "app identifier must be 1-255 visible characters".into(),
        ));
    }
    let mut map = load_overrides(paths)?;
    if values.is_empty() {
        map.remove(app_id);
    } else {
        map.insert(
            app_id.to_string(),
            AppOverride {
                app_id: app_id.to_string(),
                app_name: app_name
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                values,
            },
        );
    }
    save_overrides(paths, &map)?;
    Ok(map)
}

pub fn reset_app_override(paths: &HewnPaths, app_id: &str) -> Result<AppOverrideMap, StoreError> {
    let mut map = load_overrides(paths)?;
    map.remove(app_id.trim());
    save_overrides(paths, &map)?;
    Ok(map)
}

pub fn load_app_settings(paths: &HewnPaths) -> Result<AppSettings, StoreError> {
    match read_to_string_if_exists(&paths.app_settings_file())? {
        None => Ok(AppSettings::default()),
        Some(raw) => {
            let value: serde_json::Value =
                serde_json::from_str(&raw).map_err(|e| StoreError::Json(e.to_string()))?;
            let found = value
                .get("schemaVersion")
                .and_then(|v| v.as_u64())
                .unwrap_or(CURRENT_APP_SETTINGS_SCHEMA as u64) as u32;
            if found > CURRENT_APP_SETTINGS_SCHEMA {
                return Err(StoreError::UnsupportedSchema(found));
            }
            let mut settings: AppSettings = serde_json::from_value(value)
                .map_err(|e| StoreError::Json(e.to_string()))?;
            settings.schema_version = CURRENT_APP_SETTINGS_SCHEMA;
            Ok(settings)
        }
    }
}

pub fn save_app_settings(paths: &HewnPaths, settings: &AppSettings) -> Result<(), StoreError> {
    paths.ensure()?;
    let mut value = settings.clone();
    value.schema_version = CURRENT_APP_SETTINGS_SCHEMA;
    let raw = serde_json::to_string_pretty(&value).map_err(|e| StoreError::Json(e.to_string()))?;
    atomic_write(&paths.app_settings_file(), raw.as_bytes())?;
    Ok(())
}

pub fn load_glossary(paths: &HewnPaths) -> Result<Glossary, StoreError> {
    match read_to_string_if_exists(&paths.glossary_file())? {
        None => Ok(Glossary::default()),
        Some(raw) => Ok(Glossary::from_json_str(&raw)?),
    }
}

pub fn save_glossary(paths: &HewnPaths, glossary: &Glossary) -> Result<(), StoreError> {
    paths.ensure()?;
    glossary.validate()?;
    atomic_write(&paths.glossary_file(), glossary.to_json_string().as_bytes())?;
    Ok(())
}

pub const HISTORY_SCHEMA: u32 = 1;
pub const HISTORY_MAX_ENTRIES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub created_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryFile {
    schema_version: u32,
    entries: Vec<HistoryEntry>,
}

/// History is only returned when the user opted in; turning opt-in off hides it immediately.
pub fn load_history(paths: &HewnPaths, opted_in: bool) -> Result<Vec<HistoryEntry>, StoreError> {
    if !opted_in {
        return Ok(Vec::new());
    }
    match read_to_string_if_exists(&paths.history_file())? {
        None => Ok(Vec::new()),
        Some(raw) => {
            let file: HistoryFile =
                serde_json::from_str(&raw).map_err(|e| StoreError::Json(e.to_string()))?;
            if file.schema_version > HISTORY_SCHEMA {
                return Err(StoreError::UnsupportedSchema(file.schema_version));
            }
            Ok(file.entries)
        }
    }
}

pub fn save_history(paths: &HewnPaths, mut entries: Vec<HistoryEntry>) -> Result<(), StoreError> {
    paths.ensure()?;
    if entries.len() > HISTORY_MAX_ENTRIES {
        let drop = entries.len() - HISTORY_MAX_ENTRIES;
        entries.drain(0..drop);
    }
    let raw = serde_json::to_string_pretty(&serde_json::json!({
        "schemaVersion": HISTORY_SCHEMA,
        "entries": entries,
    }))
    .map_err(|e| StoreError::Json(e.to_string()))?;
    atomic_write(&paths.history_file(), raw.as_bytes())?;
    Ok(())
}

pub fn delete_history(paths: &HewnPaths) -> Result<(), StoreError> {
    match std::fs::remove_file(paths.history_file()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(StoreError::Io(e)),
    }
}

/// Convenience used by tests and UI: persist global preferences and optional single-script changes.
pub fn update_global_preferences(
    paths: &HewnPaths,
    spoken_language: Option<hewn_core::SpokenLanguage>,
    hi_script: Option<ScriptPreference>,
    kn_script: Option<ScriptPreference>,
) -> Result<GlobalPreferences, StoreError> {
    let mut prefs = load_preferences(paths)?;
    if let Some(v) = spoken_language {
        prefs.spoken_language = v;
    }
    if let Some(v) = hi_script {
        prefs.hi_script = v;
    }
    if let Some(v) = kn_script {
        prefs.kn_script = v;
    }
    save_preferences(paths, &prefs)?;
    Ok(prefs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hewn_core::glossary::GlossaryEntry;
    use hewn_core::ScriptPreference;
    use hewn_core::SpokenLanguage;

    fn temp_root(name: &str) -> HewnPaths {
        let dir = std::env::temp_dir().join(format!(
            "hewn-store-test-{name}-{}-{}",
            std::process::id(),
            now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        HewnPaths::new(dir)
    }

    #[test]
    fn preferences_roundtrip_survives_restart_and_rejects_newer_schema() {
        let paths = temp_root("prefs");
        let mut prefs = GlobalPreferences::default();
        prefs.spoken_language = SpokenLanguage::Kn;
        prefs.kn_script = ScriptPreference::Romanized;
        save_preferences(&paths, &prefs).unwrap();
        // Simulate restart: load fresh from disk.
        assert_eq!(load_preferences(&paths).unwrap(), prefs);
        // Corrupt/newer schema is reported, never overwritten silently.
        std::fs::write(
            paths.preferences_file(),
            r#"{"schemaVersion":9,"spokenLanguage":"hi","hiScript":"native","knScript":"native"}"#,
        )
        .unwrap();
        assert!(matches!(load_preferences(&paths), Err(StoreError::Preferences(_))));
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn independent_switches_and_overrides_persist() {
        let paths = temp_root("overrides");
        update_global_preferences(
            &paths,
            Some(SpokenLanguage::Auto),
            Some(ScriptPreference::Romanized),
            None,
        )
        .unwrap();
        let prefs = load_preferences(&paths).unwrap();
        assert_eq!(prefs.hi_script, ScriptPreference::Romanized);
        assert_eq!(prefs.kn_script, ScriptPreference::Native);
        assert_eq!(prefs.spoken_language, SpokenLanguage::Auto);

        set_app_override(
            &paths,
            "com.apple.TextEdit",
            Some("TextEdit".into()),
            hewn_core::prefs::PreferenceOverride {
                spoken_language: Some(SpokenLanguage::Kn),
                hi_script: None,
                kn_script: Some(ScriptPreference::Romanized),
                output_mode: None,
            },
        )
        .unwrap();
        let map = load_overrides(&paths).unwrap();
        let resolved = hewn_core::resolve_preferences(&prefs, &map, Some("com.apple.TextEdit"));
        assert_eq!(resolved.spoken_language, SpokenLanguage::Kn);
        assert_eq!(resolved.hi_script, ScriptPreference::Romanized); // inherited global
        assert_eq!(resolved.kn_script, ScriptPreference::Romanized);
        reset_app_override(&paths, "com.apple.TextEdit").unwrap();
        assert!(load_overrides(&paths).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn output_mode_persists_for_global_and_mode_only_override() {
        use hewn_core::prefs::PreferenceOverride;
        use hewn_core::OutputMode;
        let paths = temp_root("output-mode");
        let mut prefs = GlobalPreferences::default();
        prefs.spoken_language = SpokenLanguage::Fr;
        prefs.output_mode = Some(OutputMode::TranslateToEnglish);
        save_preferences(&paths, &prefs).unwrap();
        let raw = std::fs::read_to_string(paths.preferences_file()).unwrap();
        assert!(raw.contains("\"outputMode\": \"translateToEnglish\""), "{raw}");
        assert_eq!(load_preferences(&paths).unwrap(), prefs);

        // An override containing only outputMode is non-empty and persists.
        set_app_override(
            &paths,
            "com.apple.Notes",
            Some("Notes".into()),
            PreferenceOverride {
                output_mode: Some(OutputMode::Plain),
                ..Default::default()
            },
        )
        .unwrap();
        let map = load_overrides(&paths).unwrap();
        let saved = map.get("com.apple.Notes").expect("mode-only override persisted");
        assert_eq!(saved.values.output_mode, Some(OutputMode::Plain));
        assert!(saved.values.spoken_language.is_none());
        assert!(saved.values.hi_script.is_none());
        assert!(saved.values.kn_script.is_none());
        let resolved = hewn_core::resolve_preferences(&prefs, &map, Some("com.apple.Notes"));
        assert_eq!(resolved.output_mode, Some(OutputMode::Plain));
        assert_eq!(resolved.hi_script, ScriptPreference::Native);
        assert_eq!(resolved.kn_script, ScriptPreference::Native);
        assert_eq!(resolved.spoken_language, SpokenLanguage::Fr);
        let raw_over = std::fs::read_to_string(paths.overrides_file()).unwrap();
        assert!(raw_over.contains("\"outputMode\": \"plain\""), "{raw_over}");

        // Explicit mode toggling round-trips through update_global_preferences unchanged.
        update_global_preferences(&paths, None, None, None).unwrap();
        assert_eq!(load_preferences(&paths).unwrap().output_mode, Some(OutputMode::TranslateToEnglish));
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn legacy_schema0_preferences_without_output_mode_migrate_and_newer_is_rejected() {
        let paths = temp_root("legacy-mode");
        paths.ensure().unwrap();
        std::fs::write(
            paths.preferences_file(),
            r#"{"spokenLanguage":"hi","hiScript":"romanized","knScript":"native"}"#,
        )
        .unwrap();
        let legacy = load_preferences(&paths).unwrap();
        assert_eq!(legacy.schema_version, 1);
        assert_eq!(legacy.output_mode, None);
        assert_eq!(legacy.hi_script, ScriptPreference::Romanized);

        std::fs::write(
            paths.preferences_file(),
            r#"{"schemaVersion":2,"spokenLanguage":"hi","hiScript":"native","knScript":"native","outputMode":"hinglish"}"#,
        )
        .unwrap();
        assert!(matches!(load_preferences(&paths), Err(StoreError::Preferences(_))));
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn glossary_roundtrip_stays_local_and_separate() {
        let paths = temp_root("glossary");
        let mut g = Glossary::default();
        g.add("Shivaji", None).unwrap();
        save_glossary(&paths, &g).unwrap();
        let loaded = load_glossary(&paths).unwrap();
        assert_eq!(loaded.entries, vec![GlossaryEntry { term: "Shivaji".into(), note: None }]);
        assert!(!paths.history_file().exists());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn history_is_opt_in_and_deletable() {
        let paths = temp_root("history");
        let entries = vec![HistoryEntry {
            id: "1".into(),
            created_at_unix: 10,
            app_name: Some("TextEdit".into()),
            text: "hello".into(),
        }];
        save_history(&paths, entries.clone()).unwrap();
        assert!(load_history(&paths, false).unwrap().is_empty());
        assert_eq!(load_history(&paths, true).unwrap(), entries);
        delete_history(&paths).unwrap();
        assert!(load_history(&paths, true).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn app_settings_defaults_and_roundtrip() {
        let paths = temp_root("appsettings");
        let defaults = load_app_settings(&paths).unwrap();
        assert_eq!(defaults.theme, hewn_core::prefs::ThemePreference::Dark);
        assert_eq!(defaults.accent, hewn_core::prefs::AccentPreference::Graphite);
        assert!(!defaults.onboarding_complete);
        assert!(!defaults.save_history);
        let mut s = defaults.clone();
        s.theme = hewn_core::prefs::ThemePreference::System;
        s.accent = hewn_core::prefs::AccentPreference::Petrol;
        s.onboarding_complete = true;
        save_app_settings(&paths, &s).unwrap();
        assert_eq!(load_app_settings(&paths).unwrap(), s);
        let raw = std::fs::read_to_string(paths.app_settings_file()).unwrap();
        assert!(raw.contains("\"accent\": \"petrol\""), "{raw}");
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn legacy_app_settings_without_accent_loads_graphite_without_rewriting() {
        let paths = temp_root("legacy-accent");
        paths.ensure().unwrap();
        std::fs::write(
            paths.app_settings_file(),
            r#"{"schemaVersion":1,"theme":"light","onboardingComplete":true,"rewriteEnabled":true,"saveHistory":false,"shortcut":"Option"}"#,
        )
        .unwrap();
        let loaded = load_app_settings(&paths).unwrap();
        assert_eq!(loaded.accent, hewn_core::prefs::AccentPreference::Graphite);
        assert!(loaded.onboarding_complete);
        assert!(loaded.rewrite_enabled);
        // Loading must not mutate the persisted file; the next explicit save adds the field.
        let raw = std::fs::read_to_string(paths.app_settings_file()).unwrap();
        assert!(!raw.contains("\"accent\""), "{raw}");
        let mut next = loaded.clone();
        next.accent = hewn_core::prefs::AccentPreference::Purple;
        save_app_settings(&paths, &next).unwrap();
        assert_eq!(load_app_settings(&paths).unwrap().accent, hewn_core::prefs::AccentPreference::Purple);
        let _ = std::fs::remove_dir_all(&paths.root);
    }
}
