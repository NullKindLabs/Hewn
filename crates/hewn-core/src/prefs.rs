use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::lang::{ScriptPreference, SpokenLanguage};

/// Current schema version of the global preference record.
pub const CURRENT_PREFS_SCHEMA: u32 = 1;

/// Versioned global preference record. Field names mirror PLAN.md:
/// `spokenLanguage`, `hiScript`, `knScript`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalPreferences {
    pub schema_version: u32,
    pub spoken_language: SpokenLanguage,
    pub hi_script: ScriptPreference,
    pub kn_script: ScriptPreference,
}

impl Default for GlobalPreferences {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_PREFS_SCHEMA,
            spoken_language: SpokenLanguage::Auto,
            hi_script: ScriptPreference::Native,
            kn_script: ScriptPreference::Native,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PrefsError {
    #[error("preferences were written by a newer Hewn version (schema {found}, supported {supported})")]
    NewerSchema { found: u32, supported: u32 },
    #[error("preferences JSON is invalid: {0}")]
    Invalid(String),
}

impl GlobalPreferences {
    pub fn new(
        spoken_language: SpokenLanguage,
        hi_script: ScriptPreference,
        kn_script: ScriptPreference,
    ) -> Self {
        Self {
            schema_version: CURRENT_PREFS_SCHEMA,
            spoken_language,
            hi_script,
            kn_script,
        }
    }

    /// Parse a persisted record, migrating older unversioned (schema 0) files.
    /// Newer schema versions are rejected instead of being silently rewritten.
    pub fn from_json_str(raw: &str) -> Result<Self, PrefsError> {
        let mut value: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| PrefsError::Invalid(e.to_string()))?;
        let found = value
            .get("schemaVersion")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        if found > CURRENT_PREFS_SCHEMA {
            return Err(PrefsError::NewerSchema {
                found,
                supported: CURRENT_PREFS_SCHEMA,
            });
        }
        // Schema 0 had the same field names without a version and defaulted missing fields.
        if let Some(obj) = value.as_object_mut() {
            if !obj.contains_key("schemaVersion") {
                obj.insert("schemaVersion".into(), serde_json::json!(CURRENT_PREFS_SCHEMA));
            }
        }
        let mut prefs: GlobalPreferences = serde_json::from_value(value)
            .map_err(|e| PrefsError::Invalid(e.to_string()))?;
        prefs.schema_version = CURRENT_PREFS_SCHEMA;
        Ok(prefs)
    }

    pub fn to_json_string(&self) -> String {
        serde_json::to_string_pretty(self).expect("preferences serialize")
    }
}

/// Optional per-app override. Every unset field inherits the global value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PreferenceOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spoken_language: Option<SpokenLanguage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hi_script: Option<ScriptPreference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kn_script: Option<ScriptPreference>,
}

impl PreferenceOverride {
    pub fn is_empty(&self) -> bool {
        self.spoken_language.is_none() && self.hi_script.is_none() && self.kn_script.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppOverride {
    pub app_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(flatten)]
    pub values: PreferenceOverride,
}

/// Persisted map of stable destination app identifiers to overrides.
pub type AppOverrideMap = BTreeMap<String, AppOverride>;

/// Preferences resolved once at shortcut press for the destination app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPreferences {
    pub schema_version: u32,
    pub spoken_language: SpokenLanguage,
    pub hi_script: ScriptPreference,
    pub kn_script: ScriptPreference,
    /// `Some(app_id)` when an override entry for that app was found; `None` means global.
    pub resolved_from_app: Option<String>,
    pub spoken_language_overridden: bool,
    pub hi_script_overridden: bool,
    pub kn_script_overridden: bool,
}

impl Default for ResolvedPreferences {
    fn default() -> Self {
        Self::global(&GlobalPreferences::default())
    }
}

impl ResolvedPreferences {
    pub fn global(prefs: &GlobalPreferences) -> Self {
        Self {
            schema_version: prefs.schema_version,
            spoken_language: prefs.spoken_language,
            hi_script: prefs.hi_script,
            kn_script: prefs.kn_script,
            resolved_from_app: None,
            spoken_language_overridden: false,
            hi_script_overridden: false,
            kn_script_overridden: false,
        }
    }

    /// Used for per-session script switching in Review: changes only the copied session
    /// preferences, never the stored global or per-app records.
    pub fn with_scripts(mut self, hi_script: ScriptPreference, kn_script: ScriptPreference) -> Self {
        self.hi_script = hi_script;
        self.kn_script = kn_script;
        self.hi_script_overridden = true;
        self.kn_script_overridden = true;
        self
    }
}

/// Resolve global preferences with an optional destination-app override.
/// Unknown apps and missing fields inherit the global value. Pure and deterministic.
pub fn resolve_preferences(
    global: &GlobalPreferences,
    overrides: &AppOverrideMap,
    destination_app_id: Option<&str>,
) -> ResolvedPreferences {
    let mut resolved = ResolvedPreferences::global(global);
    let Some(app_id) = destination_app_id else {
        return resolved;
    };
    let Some(over) = overrides.get(app_id) else {
        return resolved;
    };
    resolved.resolved_from_app = Some(app_id.to_string());
    if let Some(v) = over.values.spoken_language {
        resolved.spoken_language = v;
        resolved.spoken_language_overridden = true;
    }
    if let Some(v) = over.values.hi_script {
        resolved.hi_script = v;
        resolved.hi_script_overridden = true;
    }
    if let Some(v) = over.values.kn_script {
        resolved.kn_script = v;
        resolved.kn_script_overridden = true;
    }
    resolved
}

/// Appearance follows the OS live in System mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Local app state that is not part of the dictation preference record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub schema_version: u32,
    pub theme: ThemePreference,
    pub onboarding_complete: bool,
    /// Optional local rewrite before insertion. Off until a rewrite model is installed and chosen.
    pub rewrite_enabled: bool,
    /// Retained history is opt-in, local and deletable.
    pub save_history: bool,
    pub shortcut: String,
}

pub const CURRENT_APP_SETTINGS_SCHEMA: u32 = 1;

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_APP_SETTINGS_SCHEMA,
            theme: ThemePreference::Dark,
            onboarding_complete: false,
            rewrite_enabled: false,
            save_history: false,
            shortcut: if cfg!(target_os = "macos") { "Option" } else { "Control+Shift+Space" }.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_plan() {
        let p = GlobalPreferences::default();
        assert_eq!(p.spoken_language, SpokenLanguage::Auto);
        assert_eq!(p.hi_script, ScriptPreference::Native);
        assert_eq!(p.kn_script, ScriptPreference::Native);
        assert_eq!(p.schema_version, 1);
    }

    #[test]
    fn override_inherits_unset_fields_and_switches_are_independent() {
        let mut global = GlobalPreferences::default();
        global.spoken_language = SpokenLanguage::Hi;
        global.hi_script = ScriptPreference::Romanized;
        let mut overrides = AppOverrideMap::new();
        overrides.insert(
            "com.apple.Notes".into(),
            AppOverride {
                app_id: "com.apple.Notes".into(),
                app_name: Some("Notes".into()),
                values: PreferenceOverride {
                    spoken_language: Some(SpokenLanguage::Kn),
                    hi_script: None, // inherits Romanized
                    kn_script: Some(ScriptPreference::Romanized),
                },
            },
        );
        let r = resolve_preferences(&global, &overrides, Some("com.apple.Notes"));
        assert_eq!(r.spoken_language, SpokenLanguage::Kn);
        assert_eq!(r.hi_script, ScriptPreference::Romanized);
        assert_eq!(r.kn_script, ScriptPreference::Romanized);
        assert_eq!(r.resolved_from_app.as_deref(), Some("com.apple.Notes"));

        // Unknown app and missing destination fall back to global untouched.
        let unknown = resolve_preferences(&global, &overrides, Some("com.example.Other"));
        assert_eq!(unknown, ResolvedPreferences::global(&global));
        let none = resolve_preferences(&global, &overrides, None);
        assert_eq!(none, ResolvedPreferences::global(&global));
        // Global itself is never mutated by resolution.
        assert_eq!(global.spoken_language, SpokenLanguage::Hi);
        assert_eq!(global.kn_script, ScriptPreference::Native);
    }

    #[test]
    fn newer_schema_is_rejected_and_legacy_is_migrated() {
        let newer = r#"{"schemaVersion": 99, "spokenLanguage": "hi", "hiScript": "romanized", "knScript": "native"}"#;
        assert_eq!(
            GlobalPreferences::from_json_str(newer),
            Err(PrefsError::NewerSchema {
                found: 99,
                supported: 1
            })
        );
        let legacy = r#"{"spokenLanguage": "hi", "hiScript": "romanized", "knScript": "native"}"#;
        let migrated = GlobalPreferences::from_json_str(legacy).unwrap();
        assert_eq!(migrated.schema_version, CURRENT_PREFS_SCHEMA);
        assert_eq!(migrated.spoken_language, SpokenLanguage::Hi);
        assert_eq!(migrated.hi_script, ScriptPreference::Romanized);
    }

    #[test]
    fn json_field_names_are_stable() {
        let json = GlobalPreferences::new(
            SpokenLanguage::Kn,
            ScriptPreference::Romanized,
            ScriptPreference::Native,
        )
        .to_json_string();
        assert!(json.contains("\"schemaVersion\": 1"));
        assert!(json.contains("\"spokenLanguage\": \"kn\""));
        assert!(json.contains("\"hiScript\": \"romanized\""));
        assert!(json.contains("\"knScript\": \"native\""));
    }
}
