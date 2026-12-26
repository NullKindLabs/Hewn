use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::lang::{OutputMode, ScriptPreference, SpokenLanguage};

/// Current schema version of the global preference record.
pub const CURRENT_PREFS_SCHEMA: u32 = 1;

/// Versioned global preference record. Field names mirror PLAN.md:
/// `spokenLanguage`, `hiScript`, `knScript`; `outputMode` is the optional mutually exclusive
/// mode added later. When absent, legacy script behavior applies unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GlobalPreferences {
    pub schema_version: u32,
    pub spoken_language: SpokenLanguage,
    pub hi_script: ScriptPreference,
    pub kn_script: ScriptPreference,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_mode: Option<OutputMode>,
}

impl Default for GlobalPreferences {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_PREFS_SCHEMA,
            spoken_language: SpokenLanguage::Auto,
            hi_script: ScriptPreference::Native,
            kn_script: ScriptPreference::Native,
            output_mode: None,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PrefsError {
    #[error("preferences were written by a newer Afterquill version (schema {found}, supported {supported})")]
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
            output_mode: None,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_mode: Option<OutputMode>,
}

impl PreferenceOverride {
    pub fn is_empty(&self) -> bool {
        self.spoken_language.is_none()
            && self.hi_script.is_none()
            && self.kn_script.is_none()
            && self.output_mode.is_none()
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_mode: Option<OutputMode>,
    /// `Some(app_id)` when an override entry for that app was found; `None` means global.
    pub resolved_from_app: Option<String>,
    pub spoken_language_overridden: bool,
    pub hi_script_overridden: bool,
    pub kn_script_overridden: bool,
    #[serde(default)]
    pub output_mode_overridden: bool,
}

impl Default for ResolvedPreferences {
    fn default() -> Self {
        Self::global(&GlobalPreferences::default())
    }
}

impl ResolvedPreferences {
    pub fn global(prefs: &GlobalPreferences) -> Self {
        let mut resolved = Self {
            schema_version: prefs.schema_version,
            spoken_language: prefs.spoken_language,
            hi_script: prefs.hi_script,
            kn_script: prefs.kn_script,
            output_mode: prefs.output_mode,
            resolved_from_app: None,
            spoken_language_overridden: false,
            hi_script_overridden: false,
            kn_script_overridden: false,
            output_mode_overridden: false,
        };
        if let Some(mode) = resolved.output_mode {
            let (hi, kn) = mode.scripts();
            resolved.hi_script = hi;
            resolved.kn_script = kn;
        }
        resolved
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
    if let Some(v) = over.values.output_mode {
        resolved.output_mode = Some(v);
        resolved.output_mode_overridden = true;
    }
    if let Some(v) = over.values.hi_script {
        resolved.hi_script = v;
        resolved.hi_script_overridden = true;
    }
    if let Some(v) = over.values.kn_script {
        resolved.kn_script = v;
        resolved.kn_script_overridden = true;
    }
    // An explicit mode (global or app override) resolves both scripts atomically. When no
    // mode is set anywhere, legacy hiScript / knScript resolution above applies unchanged.
    if let Some(mode) = resolved.output_mode {
        let (hi, kn) = mode.scripts();
        resolved.hi_script = hi;
        resolved.kn_script = kn;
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

/// Primary button and recording-indicator accent. Independent of Light/Dark appearance;
/// standard system controls keep the user's macOS accent until Afterquill replaces them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccentPreference {
    #[default]
    Graphite,
    Petrol,
    Purple,
}

/// Retention for opt-in local dictation history. New opt-ins explicitly choose SevenDays;
/// legacy opted-in records without this field keep existing entries (KeepAll) so an upgrade
/// never silently purges history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryRetention {
    SevenDays,
    KeepAll,
}

pub const HISTORY_RETENTION_DAYS: u64 = 7;
pub const HISTORY_RETENTION_SECONDS: u64 = HISTORY_RETENTION_DAYS * 24 * 60 * 60;

/// Local app state that is not part of the dictation preference record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub schema_version: u32,
    pub theme: ThemePreference,
    pub accent: AccentPreference,
    pub onboarding_complete: bool,
    /// Optional local rewrite before insertion. Off until a rewrite model is installed and chosen.
    pub rewrite_enabled: bool,
    /// Retained history is opt-in, local and deletable.
    pub save_history: bool,
    /// Explicit history retention choice. Absent on legacy records: see
    /// `effective_history_retention`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_retention: Option<HistoryRetention>,
    pub shortcut: String,
    /// Experimental warm speech helper. Enabled by default.
    pub warm_speech_helper: bool,
    /// Idle timeout in seconds before unloading the warm speech helper.
    /// `None` defaults to 90 s; `Some(0)` keeps it warm until memory pressure, model change, or quit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_helper_idle_secs: Option<u64>,
    /// Opt-in local numeric latency diagnostics (no audio, transcript, app names or paths).
    pub latency_diagnostics: bool,
}

pub const CURRENT_APP_SETTINGS_SCHEMA: u32 = 1;
pub const DEFAULT_WARM_HELPER_IDLE_SECS: u64 = 90;

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_APP_SETTINGS_SCHEMA,
            theme: ThemePreference::Dark,
            accent: AccentPreference::Graphite,
            onboarding_complete: false,
            rewrite_enabled: false,
            save_history: false,
            history_retention: None,
            shortcut: if cfg!(target_os = "macos") { "Option" } else { "Control+Shift+Space" }.to_string(),
            warm_speech_helper: true,
            warm_helper_idle_secs: None,
            latency_diagnostics: false,
        }
    }
}

impl AppSettings {
    /// Seconds to keep the warm speech helper idle before unloading (`0` = until memory pressure).
    pub fn effective_warm_helper_idle_secs(&self) -> u64 {
        self.warm_helper_idle_secs.unwrap_or(DEFAULT_WARM_HELPER_IDLE_SECS)
    }

    /// Existing users who already opted in before retention existed keep all entries. New
    /// opt-ins set `history_retention = Some(HistoryRetention::SevenDays)` explicitly. While
    /// history is off, the default shown for a fresh opt-in is seven days.
    pub fn effective_history_retention(&self) -> HistoryRetention {
        if let Some(retention) = self.history_retention {
            return retention;
        }
        if self.save_history {
            HistoryRetention::KeepAll
        } else {
            HistoryRetention::SevenDays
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
                    output_mode: None,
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
    fn app_settings_defaults_to_graphite_accent_and_old_json_still_decodes() {
        let defaults = AppSettings::default();
        assert_eq!(defaults.accent, AccentPreference::Graphite);
        let legacy: AppSettings = serde_json::from_str(
            r#"{"schemaVersion":1,"theme":"light","onboardingComplete":true,"rewriteEnabled":false,"saveHistory":false,"shortcut":"Option"}"#,
        )
        .unwrap();
        assert_eq!(legacy.accent, AccentPreference::Graphite);
        assert_eq!(legacy.theme, ThemePreference::Light);
        assert!(legacy.onboarding_complete);
    }

    #[test]
    fn accent_serializes_lowercase_and_roundtrips_all_three_values() {
        for (accent, wire) in [
            (AccentPreference::Graphite, "graphite"),
            (AccentPreference::Petrol, "petrol"),
            (AccentPreference::Purple, "purple"),
        ] {
            let mut settings = AppSettings::default();
            settings.accent = accent;
            let json = serde_json::to_string(&settings).unwrap();
            assert!(json.contains(&format!("\"accent\":\"{wire}\"")), "{json}");
            let decoded: AppSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded.accent, accent);
            assert_eq!(decoded, settings);
        }
    }

    #[test]
    fn helper_defaults_on_and_preserves_opt_out() {
        let defaults = AppSettings::default();
        assert!(defaults.warm_speech_helper);
        assert!(!defaults.latency_diagnostics);
        let legacy: AppSettings = serde_json::from_str(
            r#"{"schemaVersion":1,"theme":"dark","onboardingComplete":true,"rewriteEnabled":false,"saveHistory":false,"shortcut":"Option"}"#,
        )
        .unwrap();
        assert!(legacy.warm_speech_helper);
        assert_eq!(legacy.warm_helper_idle_secs, None);
        assert_eq!(legacy.effective_warm_helper_idle_secs(), 90);
        assert!(!legacy.latency_diagnostics);
        let mut explicit_settings = defaults.clone();
        explicit_settings.warm_speech_helper = false;
        explicit_settings.warm_helper_idle_secs = Some(0);
        explicit_settings.latency_diagnostics = true;
        let wire = serde_json::to_string(&explicit_settings).unwrap();
        assert!(wire.contains("\"warmSpeechHelper\":false"), "{wire}");
        assert!(wire.contains("\"warmHelperIdleSecs\":0"), "{wire}");
        assert!(wire.contains("\"latencyDiagnostics\":true"), "{wire}");
        let decoded: AppSettings = serde_json::from_str(&wire).unwrap();
        assert_eq!(decoded, explicit_settings);
        assert_eq!(decoded.effective_warm_helper_idle_secs(), 0);
    }

    #[test]
    fn history_retention_defaults_safely_for_legacy_and_new_opt_ins() {
        let mut settings = AppSettings::default();
        settings.save_history = false;
        assert_eq!(settings.history_retention, None);
        assert_eq!(settings.effective_history_retention(), HistoryRetention::SevenDays);
        // Legacy opted-in record without retention keeps all existing entries.
        settings.save_history = true;
        assert_eq!(settings.effective_history_retention(), HistoryRetention::KeepAll);
        // Explicit new opt-in is seven days; explicit keep-all stays available.
        settings.history_retention = Some(HistoryRetention::SevenDays);
        assert_eq!(settings.effective_history_retention(), HistoryRetention::SevenDays);
        settings.history_retention = Some(HistoryRetention::KeepAll);
        assert_eq!(settings.effective_history_retention(), HistoryRetention::KeepAll);
        let wire = serde_json::to_string(&settings).unwrap();
        assert!(wire.contains("\"historyRetention\":\"keepAll\""), "{wire}");
        let decoded: AppSettings = serde_json::from_str(&wire).unwrap();
        assert_eq!(decoded.history_retention, Some(HistoryRetention::KeepAll));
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
    fn every_language_persists_under_the_existing_schema() {
        for language in SpokenLanguage::ALL {
            let prefs = GlobalPreferences::new(language, ScriptPreference::Native, ScriptPreference::Native);
            let json = prefs.to_json_string();
            assert!(json.contains(&format!("\"spokenLanguage\": \"{}\"", language.code())), "{json}");
            assert_eq!(GlobalPreferences::from_json_str(&json).unwrap(), prefs);
        }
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
        assert!(!json.contains("outputMode"), "unset outputMode is omitted: {json}");
    }

    #[test]
    fn schema_v1_decode_without_output_mode_preserves_legacy_scripts() {
        let legacy_both = r#"{"schemaVersion":1,"spokenLanguage":"hi","hiScript":"romanized","knScript":"romanized"}"#;
        let decoded = GlobalPreferences::from_json_str(legacy_both).unwrap();
        assert_eq!(decoded.output_mode, None);
        assert_eq!(decoded.hi_script, ScriptPreference::Romanized);
        assert_eq!(decoded.kn_script, ScriptPreference::Romanized);
        let resolved = ResolvedPreferences::global(&decoded);
        assert_eq!(resolved.output_mode, None);
        assert_eq!(resolved.hi_script, ScriptPreference::Romanized);
        assert_eq!(resolved.kn_script, ScriptPreference::Romanized);
        assert!(!resolved.output_mode_overridden);
    }

    #[test]
    fn output_mode_roundtrips_with_camel_case_wire_values() {
        for (mode, wire) in [
            (OutputMode::Plain, "plain"),
            (OutputMode::TranslateToEnglish, "translateToEnglish"),
            (OutputMode::Hinglish, "hinglish"),
        ] {
            let mut prefs = GlobalPreferences::default();
            prefs.output_mode = Some(mode);
            let json = prefs.to_json_string();
            assert!(json.contains(&format!("\"outputMode\": \"{wire}\"")), "{json}");
            let decoded = GlobalPreferences::from_json_str(&json).unwrap();
            assert_eq!(decoded.output_mode, Some(mode));
            // Legacy script fields are still written on disk.
            assert!(json.contains("\"hiScript\""));
            assert!(json.contains("\"knScript\""));
        }
    }

    #[test]
    fn explicit_mode_resolves_scripts_atomically_and_overrides_inherit() {
        let mut global = GlobalPreferences::new(
            SpokenLanguage::Auto,
            ScriptPreference::Romanized, // deliberately conflicting legacy field
            ScriptPreference::Romanized,
        );
        global.output_mode = Some(OutputMode::TranslateToEnglish);
        let plain_global = ResolvedPreferences::global(&global);
        assert_eq!(plain_global.output_mode, Some(OutputMode::TranslateToEnglish));
        assert_eq!(plain_global.hi_script, ScriptPreference::Native);
        assert_eq!(plain_global.kn_script, ScriptPreference::Native);

        let mut overrides = AppOverrideMap::new();
        overrides.insert(
            "only.spoken".into(),
            AppOverride {
                app_id: "only.spoken".into(),
                app_name: None,
                values: PreferenceOverride {
                    spoken_language: Some(SpokenLanguage::Fr),
                    ..Default::default()
                },
            },
        );
        let spoken_only = resolve_preferences(&global, &overrides, Some("only.spoken"));
        assert_eq!(spoken_only.spoken_language, SpokenLanguage::Fr);
        assert_eq!(spoken_only.output_mode, Some(OutputMode::TranslateToEnglish));
        assert!(!spoken_only.output_mode_overridden);
        assert_eq!(spoken_only.hi_script, ScriptPreference::Native);

        overrides.insert(
            "explicit.plain".into(),
            AppOverride {
                app_id: "explicit.plain".into(),
                app_name: None,
                values: PreferenceOverride {
                    output_mode: Some(OutputMode::Plain),
                    hi_script: Some(ScriptPreference::Romanized),
                    ..Default::default()
                },
            },
        );
        let explicit_plain = resolve_preferences(&global, &overrides, Some("explicit.plain"));
        assert_eq!(explicit_plain.output_mode, Some(OutputMode::Plain));
        assert!(explicit_plain.output_mode_overridden);
        assert_eq!(explicit_plain.hi_script, ScriptPreference::Native);
        assert_eq!(explicit_plain.kn_script, ScriptPreference::Native);

        overrides.insert(
            "explicit.hinglish".into(),
            AppOverride {
                app_id: "explicit.hinglish".into(),
                app_name: None,
                values: PreferenceOverride {
                    output_mode: Some(OutputMode::Hinglish),
                    ..Default::default()
                },
            },
        );
        let explicit_hinglish = resolve_preferences(&global, &overrides, Some("explicit.hinglish"));
        assert_eq!(explicit_hinglish.output_mode, Some(OutputMode::Hinglish));
        assert_eq!(explicit_hinglish.hi_script, ScriptPreference::Romanized);
        assert_eq!(explicit_hinglish.kn_script, ScriptPreference::Native);
        assert!(explicit_hinglish.output_mode_overridden);

        // Explicit JSON null (or absent field) inherits the global output mode.
        let null_mode_override: AppOverride = serde_json::from_str(
            r#"{"appId":"null.mode","spokenLanguage":"es","outputMode":null}"#,
        )
        .unwrap();
        overrides.insert("null.mode".into(), null_mode_override);
        let null_inherited = resolve_preferences(&global, &overrides, Some("null.mode"));
        assert_eq!(null_inherited.output_mode, Some(OutputMode::TranslateToEnglish));
        assert!(!null_inherited.output_mode_overridden);
        assert_eq!(null_inherited.spoken_language, SpokenLanguage::Es);
        assert_eq!(null_inherited.hi_script, ScriptPreference::Native);

        // Legacy global mode absent: override modes still resolve atomically.
        let legacy_global = GlobalPreferences::new(
            SpokenLanguage::Auto,
            ScriptPreference::Romanized,
            ScriptPreference::Romanized,
        );
        let legacy_plain = resolve_preferences(&legacy_global, &overrides, Some("explicit.plain"));
        assert_eq!(legacy_plain.output_mode, Some(OutputMode::Plain));
        assert_eq!(legacy_plain.hi_script, ScriptPreference::Native);
        assert_eq!(legacy_plain.kn_script, ScriptPreference::Native);
    }

    #[test]
    fn legacy_resolved_preferences_json_decodes_without_new_fields() {
        let legacy = r#"{
            "schemaVersion": 1,
            "spokenLanguage": "auto",
            "hiScript": "native",
            "knScript": "native",
            "resolvedFromApp": null,
            "spokenLanguageOverridden": false,
            "hiScriptOverridden": false,
            "knScriptOverridden": false
        }"#;
        let resolved: ResolvedPreferences = serde_json::from_str(legacy).unwrap();
        assert_eq!(resolved.output_mode, None);
        assert!(!resolved.output_mode_overridden);
    }

    #[test]
    fn null_output_mode_is_tolerated_when_decoding() {
        let with_null = r#"{"schemaVersion":1,"spokenLanguage":"en","hiScript":"native","knScript":"native","outputMode":null}"#;
        let decoded = GlobalPreferences::from_json_str(with_null).unwrap();
        assert_eq!(decoded.output_mode, None);
    }
}
