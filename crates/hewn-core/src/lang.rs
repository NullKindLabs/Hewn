use serde::{Deserialize, Serialize};

/// The five supported spoken languages plus Auto. No other language is exposed for dictation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SpokenLanguage {
    #[default]
    Auto,
    En,
    Es,
    Fr,
    Hi,
    Kn,
}

impl SpokenLanguage {
    pub const ALL: [SpokenLanguage; 6] = [
        SpokenLanguage::Auto,
        SpokenLanguage::En,
        SpokenLanguage::Es,
        SpokenLanguage::Fr,
        SpokenLanguage::Hi,
        SpokenLanguage::Kn,
    ];

    /// The five languages that can be selected explicitly (Auto excluded).
    pub const SUPPORTED: [SpokenLanguage; 5] = [
        SpokenLanguage::En,
        SpokenLanguage::Es,
        SpokenLanguage::Fr,
        SpokenLanguage::Hi,
        SpokenLanguage::Kn,
    ];

    pub fn code(self) -> &'static str {
        match self {
            SpokenLanguage::Auto => "auto",
            SpokenLanguage::En => "en",
            SpokenLanguage::Es => "es",
            SpokenLanguage::Fr => "fr",
            SpokenLanguage::Hi => "hi",
            SpokenLanguage::Kn => "kn",
        }
    }

    pub fn from_code(code: &str) -> Option<SpokenLanguage> {
        match code.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(SpokenLanguage::Auto),
            "en" => Some(SpokenLanguage::En),
            "es" => Some(SpokenLanguage::Es),
            "fr" => Some(SpokenLanguage::Fr),
            "hi" => Some(SpokenLanguage::Hi),
            "kn" => Some(SpokenLanguage::Kn),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            SpokenLanguage::Auto => "Auto",
            SpokenLanguage::En => "English",
            SpokenLanguage::Es => "Spanish",
            SpokenLanguage::Fr => "French",
            SpokenLanguage::Hi => "Hindi",
            SpokenLanguage::Kn => "Kannada",
        }
    }

    /// Map a BCP 47-ish recognition label ("en-US", "hi_IN", "zh", "kn") to one of the five
    /// exposed languages. Returns `None` for unsupported or unknown labels.
    pub fn from_bcp47(tag: &str) -> Option<SpokenLanguage> {
        let primary = tag
            .trim()
            .split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match primary.as_str() {
            "en" => Some(SpokenLanguage::En),
            "es" => Some(SpokenLanguage::Es),
            "fr" => Some(SpokenLanguage::Fr),
            "hi" => Some(SpokenLanguage::Hi),
            "kn" => Some(SpokenLanguage::Kn),
            _ => None,
        }
    }

    /// Language hints are passed to the recognizer; Auto never becomes a translation request.
    pub fn to_whisper_code(self) -> &'static str {
        match self {
            SpokenLanguage::Auto => "auto",
            SpokenLanguage::En => "en",
            SpokenLanguage::Es => "es",
            SpokenLanguage::Fr => "fr",
            SpokenLanguage::Hi => "hi",
            SpokenLanguage::Kn => "kn",
        }
    }
}

/// How Hindi (Devanagari) or Kannada (Kannada script) runs are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ScriptPreference {
    #[default]
    Native,
    Romanized,
}

impl ScriptPreference {
    pub fn as_str(self) -> &'static str {
        match self {
            ScriptPreference::Native => "native",
            ScriptPreference::Romanized => "romanized",
        }
    }

    pub fn from_str(s: &str) -> Option<ScriptPreference> {
        match s.trim().to_ascii_lowercase().as_str() {
            "native" => Some(ScriptPreference::Native),
            "romanized" => Some(ScriptPreference::Romanized),
            _ => None,
        }
    }
}

/// Mutually exclusive output modes. `Plain` and `TranslateToEnglish` write native scripts;
/// `Hinglish` writes Hindi in Romanized Latin letters while keeping Kannada native.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputMode {
    Plain,
    TranslateToEnglish,
    Hinglish,
}

impl OutputMode {
    pub fn as_str(self) -> &'static str {
        match self {
            OutputMode::Plain => "plain",
            OutputMode::TranslateToEnglish => "translateToEnglish",
            OutputMode::Hinglish => "hinglish",
        }
    }

    /// Effective script preferences for an explicit mode. Resolved atomically so legacy
    /// `hiScript` / `knScript` fields on disk cannot make a mode contradictory.
    pub fn scripts(self) -> (ScriptPreference, ScriptPreference) {
        match self {
            OutputMode::Plain | OutputMode::TranslateToEnglish => {
                (ScriptPreference::Native, ScriptPreference::Native)
            }
            OutputMode::Hinglish => (ScriptPreference::Romanized, ScriptPreference::Native),
        }
    }
}

pub fn is_devanagari_letter(c: char) -> bool {
    matches!(c as u32, 0x0904..=0x0939 | 0x0958..=0x0961 | 0x0972..=0x097F | 0x1CD0..=0x1CFF)
}

pub fn is_devanagari_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x0900..=0x0903 | 0x093A..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963 | 0x200C | 0x200D
    )
}

/// Devanagari letters, matras, virama, nukta and Vedic marks are part of a native run.
pub fn is_devanagari_run_char(c: char) -> bool {
    is_devanagari_letter(c) || is_devanagari_mark(c)
}

pub fn is_kannada_letter(c: char) -> bool {
    matches!(c as u32, 0x0C85..=0x0CB9 | 0x0CE0..=0x0CE1 | 0x0CF1..=0x0CF2)
}

pub fn is_kannada_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x0C80..=0x0C83 | 0x0CBC..=0x0CCD | 0x0CD5..=0x0CD6 | 0x0CE2..=0x0CE3 | 0x200C | 0x200D
    )
}

pub fn is_kannada_run_char(c: char) -> bool {
    is_kannada_letter(c) || is_kannada_mark(c)
}

pub fn is_indic_letter(c: char) -> bool {
    is_devanagari_letter(c) || is_kannada_letter(c)
}

pub fn contains_devanagari_letter(text: &str) -> bool {
    text.chars().any(is_devanagari_letter)
}

pub fn contains_kannada_letter(text: &str) -> bool {
    text.chars().any(is_kannada_letter)
}

pub fn contains_latin_letter(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_alphabetic())
}
