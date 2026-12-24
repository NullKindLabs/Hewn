//! Portable local glossary. Entries only carry terms (and optional notes); they never bundle
//! dictation history, transcripts, or audio.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const GLOSSARY_SCHEMA_VERSION: u32 = 1;
pub const GLOSSARY_MAX_ENTRIES: usize = 500;
pub const GLOSSARY_MAX_TERM_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryEntry {
    pub term: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glossary {
    pub schema_version: u32,
    #[serde(default)]
    pub entries: Vec<GlossaryEntry>,
}

impl Default for Glossary {
    fn default() -> Self {
        Self {
            schema_version: GLOSSARY_SCHEMA_VERSION,
            entries: Vec::new(),
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum GlossaryError {
    #[error("glossary file is invalid: {0}")]
    Invalid(String),
    #[error("glossary was written by a newer Afterquill version (schema {found})")]
    NewerSchema { found: u32 },
    #[error("glossary term must be 1 to {GLOSSARY_MAX_TERM_CHARS} characters")]
    InvalidTerm,
    #[error("glossary already has the maximum of {GLOSSARY_MAX_ENTRIES} entries")]
    Full,
    #[error("glossary entry was not found")]
    NotFound,
}

impl Glossary {
    pub fn from_json_str(raw: &str) -> Result<Self, GlossaryError> {
        let value: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| GlossaryError::Invalid(e.to_string()))?;
        // Refuse to interpret files that claim to be history or contain alternative payloads.
        let allowed = ["schemaVersion", "entries"];
        if let Some(obj) = value.as_object() {
            for key in obj.keys() {
                if !allowed.contains(&key.as_str()) {
                    return Err(GlossaryError::Invalid(format!(
                        "unexpected field \"{key}\"; glossary exports may contain only schemaVersion and entries"
                    )));
                }
            }
        }
        let found = value.get("schemaVersion").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        if found > GLOSSARY_SCHEMA_VERSION {
            return Err(GlossaryError::NewerSchema { found });
        }
        let mut glossary: Glossary =
            serde_json::from_value(value).map_err(|e| GlossaryError::Invalid(e.to_string()))?;
        glossary.schema_version = GLOSSARY_SCHEMA_VERSION;
        let mut cleaned = Glossary::default();
        for entry in glossary.entries {
            let term = entry.term.trim().to_string();
            if term.is_empty() {
                return Err(GlossaryError::Invalid("empty glossary term".into()));
            }
            if cleaned.find(&term).is_none() {
                cleaned.entries.push(GlossaryEntry {
                    term,
                    note: entry.note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
                });
            }
        }
        if cleaned.entries.len() > GLOSSARY_MAX_ENTRIES {
            return Err(GlossaryError::Full);
        }
        cleaned.validate()?;
        Ok(cleaned)
    }

    pub fn validate(&self) -> Result<(), GlossaryError> {
        if self.entries.len() > GLOSSARY_MAX_ENTRIES {
            return Err(GlossaryError::Full);
        }
        for e in &self.entries {
            let len = e.term.chars().count();
            if len == 0 || len > GLOSSARY_MAX_TERM_CHARS || e.term.chars().any(|c| c.is_control()) {
                return Err(GlossaryError::InvalidTerm);
            }
        }
        Ok(())
    }

    pub fn find(&self, term: &str) -> Option<&GlossaryEntry> {
        self.entries.iter().find(|e| e.term == term)
    }

    pub fn add(&mut self, term: &str, note: Option<String>) -> Result<(), GlossaryError> {
        let term = term.trim();
        let len = term.chars().count();
        if len == 0 || len > GLOSSARY_MAX_TERM_CHARS || term.chars().any(|c| c.is_control()) {
            return Err(GlossaryError::InvalidTerm);
        }
        if self.find(term).is_some() {
            return Ok(());
        }
        if self.entries.len() >= GLOSSARY_MAX_ENTRIES {
            return Err(GlossaryError::Full);
        }
        self.entries.push(GlossaryEntry {
            term: term.to_string(),
            note: note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
        });
        Ok(())
    }

    pub fn remove(&mut self, term: &str) -> Result<(), GlossaryError> {
        let before = self.entries.len();
        self.entries.retain(|e| e.term != term);
        if self.entries.len() == before {
            Err(GlossaryError::NotFound)
        } else {
            Ok(())
        }
    }

    pub fn terms(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.term.clone()).collect()
    }

    pub fn to_json_string(&self) -> String {
        serde_json::to_string_pretty(self).expect("glossary serialize")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_dedupe_remove_and_roundtrip() {
        let mut g = Glossary::default();
        g.add("Shivaji", None).unwrap();
        g.add("  Shivaji  ", None).unwrap();
        g.add("release notes", Some("product name".into())).unwrap();
        assert_eq!(g.entries.len(), 2);
        let json = g.to_json_string();
        assert!(!json.contains("transcript"));
        let restored = Glossary::from_json_str(&json).unwrap();
        assert_eq!(restored, g);
        assert_eq!(restored.terms(), vec!["Shivaji", "release notes"]);
        assert!(restored.validate().is_ok());
    }

    #[test]
    fn import_rejects_history_or_unknown_fields() {
        let raw = r#"{"schemaVersion":1,"entries":[{"term":"Alex"}],"history":["secret dictation"]}"#;
        assert!(matches!(Glossary::from_json_str(raw), Err(GlossaryError::Invalid(_))));
        let newer = r#"{"schemaVersion":7,"entries":[]}"#;
        assert_eq!(Glossary::from_json_str(newer), Err(GlossaryError::NewerSchema { found: 7 }));
        let empty = r#"{"schemaVersion":1,"entries":[{"term":"  "}]}"#;
        assert!(matches!(Glossary::from_json_str(empty), Err(GlossaryError::Invalid(_))));
    }

    #[test]
    fn limits_are_enforced() {
        let mut g = Glossary::default();
        assert_eq!(g.add("", None), Err(GlossaryError::InvalidTerm));
        let too_long = "x".repeat(GLOSSARY_MAX_TERM_CHARS + 1);
        assert_eq!(g.add(&too_long, None), Err(GlossaryError::InvalidTerm));
        for i in 0..GLOSSARY_MAX_ENTRIES {
            g.add(&format!("term{i}"), None).unwrap();
        }
        assert_eq!(g.add("one-too-many", None), Err(GlossaryError::Full));
        assert_eq!(g.remove("missing"), Err(GlossaryError::NotFound));
    }
}
