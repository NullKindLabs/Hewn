use serde::{Deserialize, Serialize};

/// The supported spoken languages plus Auto. No other language is exposed for dictation.
/// Every code is one Whisper's multilingual models accept as-is.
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
    Bn,
    Ta,
    Te,
    Ml,
    Mr,
    Gu,
    Pa,
    Ur,
    Ne,
    De,
    It,
    Pt,
    Ja,
    Ko,
    Zh,
    Ar,
    Ru,
}

impl SpokenLanguage {
    pub const ALL: [SpokenLanguage; 23] = [
        SpokenLanguage::Auto,
        SpokenLanguage::En,
        SpokenLanguage::Es,
        SpokenLanguage::Fr,
        SpokenLanguage::Hi,
        SpokenLanguage::Kn,
        SpokenLanguage::Bn,
        SpokenLanguage::Ta,
        SpokenLanguage::Te,
        SpokenLanguage::Ml,
        SpokenLanguage::Mr,
        SpokenLanguage::Gu,
        SpokenLanguage::Pa,
        SpokenLanguage::Ur,
        SpokenLanguage::Ne,
        SpokenLanguage::De,
        SpokenLanguage::It,
        SpokenLanguage::Pt,
        SpokenLanguage::Ja,
        SpokenLanguage::Ko,
        SpokenLanguage::Zh,
        SpokenLanguage::Ar,
        SpokenLanguage::Ru,
    ];

    /// The languages that can be selected explicitly (Auto excluded).
    pub const SUPPORTED: [SpokenLanguage; 22] = [
        SpokenLanguage::En,
        SpokenLanguage::Es,
        SpokenLanguage::Fr,
        SpokenLanguage::Hi,
        SpokenLanguage::Kn,
        SpokenLanguage::Bn,
        SpokenLanguage::Ta,
        SpokenLanguage::Te,
        SpokenLanguage::Ml,
        SpokenLanguage::Mr,
        SpokenLanguage::Gu,
        SpokenLanguage::Pa,
        SpokenLanguage::Ur,
        SpokenLanguage::Ne,
        SpokenLanguage::De,
        SpokenLanguage::It,
        SpokenLanguage::Pt,
        SpokenLanguage::Ja,
        SpokenLanguage::Ko,
        SpokenLanguage::Zh,
        SpokenLanguage::Ar,
        SpokenLanguage::Ru,
    ];

    pub fn code(self) -> &'static str {
        match self {
            SpokenLanguage::Auto => "auto",
            SpokenLanguage::En => "en",
            SpokenLanguage::Es => "es",
            SpokenLanguage::Fr => "fr",
            SpokenLanguage::Hi => "hi",
            SpokenLanguage::Kn => "kn",
            SpokenLanguage::Bn => "bn",
            SpokenLanguage::Ta => "ta",
            SpokenLanguage::Te => "te",
            SpokenLanguage::Ml => "ml",
            SpokenLanguage::Mr => "mr",
            SpokenLanguage::Gu => "gu",
            SpokenLanguage::Pa => "pa",
            SpokenLanguage::Ur => "ur",
            SpokenLanguage::Ne => "ne",
            SpokenLanguage::De => "de",
            SpokenLanguage::It => "it",
            SpokenLanguage::Pt => "pt",
            SpokenLanguage::Ja => "ja",
            SpokenLanguage::Ko => "ko",
            SpokenLanguage::Zh => "zh",
            SpokenLanguage::Ar => "ar",
            SpokenLanguage::Ru => "ru",
        }
    }

    pub fn from_code(code: &str) -> Option<SpokenLanguage> {
        let code = code.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|language| language.code() == code)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            SpokenLanguage::Auto => "Auto",
            SpokenLanguage::En => "English",
            SpokenLanguage::Es => "Spanish",
            SpokenLanguage::Fr => "French",
            SpokenLanguage::Hi => "Hindi",
            SpokenLanguage::Kn => "Kannada",
            SpokenLanguage::Bn => "Bengali",
            SpokenLanguage::Ta => "Tamil",
            SpokenLanguage::Te => "Telugu",
            SpokenLanguage::Ml => "Malayalam",
            SpokenLanguage::Mr => "Marathi",
            SpokenLanguage::Gu => "Gujarati",
            SpokenLanguage::Pa => "Punjabi",
            SpokenLanguage::Ur => "Urdu",
            SpokenLanguage::Ne => "Nepali",
            SpokenLanguage::De => "German",
            SpokenLanguage::It => "Italian",
            SpokenLanguage::Pt => "Portuguese",
            SpokenLanguage::Ja => "Japanese",
            SpokenLanguage::Ko => "Korean",
            SpokenLanguage::Zh => "Chinese",
            SpokenLanguage::Ar => "Arabic",
            SpokenLanguage::Ru => "Russian",
        }
    }

    /// Map a BCP 47-ish recognition label ("en-US", "hi_IN", "zh", "kn") to one of the exposed
    /// languages. Returns `None` for unsupported or unknown labels.
    pub fn from_bcp47(tag: &str) -> Option<SpokenLanguage> {
        let primary = tag
            .trim()
            .split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        Self::SUPPORTED
            .into_iter()
            .find(|language| language.code() == primary)
    }

    /// Language hints are passed to the recognizer; Auto never becomes a translation request.
    /// Stored codes and Whisper codes are identical for every supported language.
    pub fn to_whisper_code(self) -> &'static str {
        self.code()
    }

    /// Scripts a native transcript in this language is written in. Empty for Auto.
    pub fn native_scripts(self) -> &'static [WritingScript] {
        use WritingScript::*;
        match self {
            SpokenLanguage::Auto => &[],
            SpokenLanguage::En
            | SpokenLanguage::Es
            | SpokenLanguage::Fr
            | SpokenLanguage::De
            | SpokenLanguage::It
            | SpokenLanguage::Pt => &[Latin],
            SpokenLanguage::Hi | SpokenLanguage::Mr | SpokenLanguage::Ne => &[Devanagari],
            SpokenLanguage::Kn => &[Kannada],
            SpokenLanguage::Bn => &[Bengali],
            SpokenLanguage::Ta => &[Tamil],
            SpokenLanguage::Te => &[Telugu],
            SpokenLanguage::Ml => &[Malayalam],
            SpokenLanguage::Gu => &[Gujarati],
            SpokenLanguage::Pa => &[Gurmukhi],
            SpokenLanguage::Ur | SpokenLanguage::Ar => &[Arabic],
            SpokenLanguage::Ja => &[Kana, Han],
            SpokenLanguage::Ko => &[Hangul],
            SpokenLanguage::Zh => &[Han],
            SpokenLanguage::Ru => &[Cyrillic],
        }
    }

    /// Whether the bundled Whisper Small model handled this language in our checks
    /// (docs/verification/language-benchmark.md). Kannada, Bengali and Telugu failed; Malayalam,
    /// Marathi, Gujarati, Punjabi, Urdu and Nepali are untested. Hindi and Tamil fail only when
    /// translated.
    pub fn speech_is_reliable(self, translated: bool) -> bool {
        use SpokenLanguage::*;
        match self {
            Kn | Bn | Te | Ml | Mr | Gu | Pa | Ur | Ne => false,
            Hi | Ta => !translated,
            Auto | En | Es | Fr | De | It | Pt | Ja | Ko | Zh | Ar | Ru => true,
        }
    }

    /// Whisper cannot write 30 seconds of speech in these scripts in one pass, because they need
    /// many tokens for each word. Keep in step with writes_many_tokens in hewn-whisper-helper.cpp.
    pub fn fills_speech_windows(self) -> bool {
        use SpokenLanguage::*;
        matches!(self, Hi | Kn | Bn | Ta | Te | Ml | Mr | Gu | Pa | Ne)
    }

    /// Languages the small speech model mishears, where the large one is worth its extra seconds.
    /// Auto stays on the small model, which detects the language as well and answers faster.
    pub fn prefers_large_speech_model(self) -> bool {
        matches!(self, SpokenLanguage::Hi | SpokenLanguage::Ta) || !self.speech_is_reliable(false)
    }

    /// Whether Whisper Large transcribed this language well in our checks. It fixes Kannada; the
    /// other languages the small model fails on are still wrong too often or untested.
    pub fn large_speech_is_reliable(self) -> bool {
        self == SpokenLanguage::Kn || self.speech_is_reliable(false)
    }

    /// Whether the English that Whisper Large writes directly from this language can be trusted.
    pub fn large_translation_is_reliable(self) -> bool {
        self == SpokenLanguage::Hi || self.speech_is_reliable(true)
    }

    /// Whether to translate the transcript with the local translation model, instead of letting
    /// Whisper Large write English directly. This clearly helps Kannada. It did not help Telugu,
    /// Tamil or Bengali in our checks. The other weak languages are untested.
    pub fn translates_better_from_text(self) -> bool {
        use SpokenLanguage::*;
        !self.large_translation_is_reliable() && !matches!(self, Ta | Te | Bn)
    }

    /// Marathi and Nepali share Devanagari with Hindi, but the Romanized renderer only knows
    /// Hindi spelling rules. Their text must stay native even when Hinglish is enabled.
    pub fn is_non_hindi_devanagari(self) -> bool {
        matches!(self, SpokenLanguage::Mr | SpokenLanguage::Ne)
    }
}

/// Whisper Large often writes Telugu speech in Kannada letters. The two scripts are laid out in
/// parallel in Unicode, so when the user chose Telugu the letters can be moved back exactly.
pub fn restore_telugu_script(text: &str) -> String {
    text.chars()
        .map(|c| match u32::from(c) {
            code @ 0x0C80..=0x0CEF => char::from_u32(code - 0x80)
                .filter(|t| matches!(u32::from(*t), 0x0C01..=0x0C03 | 0x0C05..=0x0C6F))
                .unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// Scripts distinguished when checking a transcript against its spoken language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WritingScript {
    Latin,
    Devanagari,
    Kannada,
    Bengali,
    Tamil,
    Telugu,
    Malayalam,
    Gujarati,
    Gurmukhi,
    Arabic,
    Kana,
    Han,
    Hangul,
    Cyrillic,
}

impl WritingScript {
    pub fn display_name(self) -> &'static str {
        match self {
            WritingScript::Latin => "Latin",
            WritingScript::Devanagari => "Devanagari",
            WritingScript::Kannada => "Kannada",
            WritingScript::Bengali => "Bengali",
            WritingScript::Tamil => "Tamil",
            WritingScript::Telugu => "Telugu",
            WritingScript::Malayalam => "Malayalam",
            WritingScript::Gujarati => "Gujarati",
            WritingScript::Gurmukhi => "Gurmukhi",
            WritingScript::Arabic => "Arabic",
            WritingScript::Kana => "Japanese kana",
            WritingScript::Han => "Han",
            WritingScript::Hangul => "Hangul",
            WritingScript::Cyrillic => "Cyrillic",
        }
    }

    /// Script of a non-Latin letter. Latin letters, digits, punctuation and letters from scripts
    /// no supported language uses return `None`.
    pub fn of_non_latin_letter(c: char) -> Option<WritingScript> {
        if is_devanagari_letter(c) {
            return Some(WritingScript::Devanagari);
        }
        if is_kannada_letter(c) {
            return Some(WritingScript::Kannada);
        }
        if !c.is_alphabetic() {
            return None;
        }
        match c as u32 {
            0x0980..=0x09FF => Some(WritingScript::Bengali),
            0x0A00..=0x0A7F => Some(WritingScript::Gurmukhi),
            0x0A80..=0x0AFF => Some(WritingScript::Gujarati),
            0x0B80..=0x0BFF => Some(WritingScript::Tamil),
            0x0C00..=0x0C7F => Some(WritingScript::Telugu),
            0x0D00..=0x0D7F => Some(WritingScript::Malayalam),
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x0870..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => Some(WritingScript::Arabic),
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Some(WritingScript::Kana),
            0x3005..=0x3007
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x3FFFF => Some(WritingScript::Han),
            0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => {
                Some(WritingScript::Hangul)
            }
            0x0400..=0x052F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => {
                Some(WritingScript::Cyrillic)
            }
            _ => None,
        }
    }
}

/// Distinct non-Latin scripts used by letters in `text`, in order of first appearance.
pub fn non_latin_scripts(text: &str) -> Vec<WritingScript> {
    let mut scripts = Vec::new();
    for script in text.chars().filter_map(WritingScript::of_non_latin_letter) {
        if !scripts.contains(&script) {
            scripts.push(script);
        }
    }
    scripts
}

/// Zero-width joiners appear inside words in many scripts, so one never identifies a script.
pub fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

/// Word-internal signs in the other supported scripts that `char::is_alphanumeric` can miss
/// (viramas, nuktas, Arabic and kana combining marks). Diff tokens must not split on them.
pub fn is_other_native_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x09BC | 0x09CD // Bengali
            | 0x0A3C | 0x0A4D // Gurmukhi
            | 0x0ABC | 0x0ACD // Gujarati
            | 0x0BCD // Tamil
            | 0x0C3C | 0x0C4D // Telugu
            | 0x0D4D // Malayalam
            | 0x064B..=0x065F | 0x0670 // Arabic
            | 0x3099..=0x309A // Kana
    )
}

/// Characters that continue the word before them. `char::is_alphanumeric` misses viramas, nuktas
/// and Latin combining accents, so a term boundary check on it alone matches inside words.
pub fn continues_word(c: char) -> bool {
    c.is_alphanumeric()
        || is_devanagari_mark(c)
        || is_kannada_mark(c)
        || is_other_native_mark(c)
        || matches!(c as u32, 0x0300..=0x036F)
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
    matches!(c as u32, 0x0904..=0x0939 | 0x0950 | 0x0958..=0x0961 | 0x0972..=0x097F | 0x1CD0..=0x1CFF)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_roundtrips_through_code_serde_bcp47_and_whisper() {
        for language in SpokenLanguage::ALL {
            let code = language.code();
            assert_eq!(SpokenLanguage::from_code(code), Some(language));
            assert_eq!(serde_json::to_string(&language).unwrap(), format!("\"{code}\""));
            assert_eq!(
                serde_json::from_str::<SpokenLanguage>(&format!("\"{code}\"")).unwrap(),
                language
            );
            assert_eq!(language.to_whisper_code(), code);
        }
        for language in SpokenLanguage::SUPPORTED {
            let regional = format!("{}-XX", language.code());
            assert_eq!(SpokenLanguage::from_bcp47(&regional), Some(language));
            assert!(!language.native_scripts().is_empty(), "{language:?}");
        }
        assert_eq!(
            SpokenLanguage::SUPPORTED.map(SpokenLanguage::code),
            [
                "en", "es", "fr", "hi", "kn", "bn", "ta", "te", "ml", "mr", "gu", "pa", "ur", "ne",
                "de", "it", "pt", "ja", "ko", "zh", "ar", "ru",
            ]
        );
        for unsupported in ["auto", "nl", "sw", "yue", ""] {
            assert_eq!(SpokenLanguage::from_bcp47(unsupported), None, "{unsupported}");
        }
    }

    #[test]
    fn telugu_written_in_kannada_letters_is_restored() {
        assert_eq!(restore_telugu_script("ನಾ ಸೋದರುಡು ನದಿ ದಗ್ಗರ, 10 km"), "నా సోదరుడు నది దగ్గర, 10 km");
        let telugu = "రేపు ఉదయం 10 గంటలకు";
        assert_eq!(restore_telugu_script(telugu), telugu);
    }
}
