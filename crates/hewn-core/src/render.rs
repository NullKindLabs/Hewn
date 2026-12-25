//! Offline rendering contract (PLAN.md): immutable ASR text in, rendered text + mappings +
//! warnings out. No network, UI, microphone or text model is reachable from this module.

use serde::{Deserialize, Serialize};

use crate::lang::{
    is_devanagari_run_char, is_joiner, is_kannada_run_char, non_latin_scripts, ScriptPreference,
    SpokenLanguage, WritingScript,
};
use crate::prefs::ResolvedPreferences;
use crate::protect::{find_protected_spans, identity_spans, ProtectedSpan};
use crate::translit::{
    transliterate_word, IndicScript, TranslitError, HI_LEXICON_VERSION, KN_LEXICON_VERSION,
};

pub const HI_PACK_VERSION: &str = "hi-renderer-1.0.0";
pub const KN_PACK_VERSION: &str = "kn-renderer-1.0.0";
/// Backwards-friendly aliases used in docs/CLI output.
pub const HI_RENDERER_VERSION: &str = HI_PACK_VERSION;
pub const KN_RENDERER_VERSION: &str = KN_PACK_VERSION;

/// Which pinned renderer/lexicon packs were supplied by the caller. `None` simulates a
/// missing pack; a mismatched version simulates an incompatible pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackVersions {
    pub hi: Option<String>,
    pub kn: Option<String>,
}

impl Default for PackVersions {
    fn default() -> Self {
        Self::builtin()
    }
}

impl PackVersions {
    pub fn builtin() -> Self {
        Self {
            hi: Some(HI_PACK_VERSION.to_string()),
            kn: Some(KN_PACK_VERSION.to_string()),
        }
    }

    pub fn missing_all() -> Self {
        Self {
            hi: None,
            kn: None,
        }
    }

    fn hi_ok(&self) -> bool {
        self.hi.as_deref() == Some(HI_PACK_VERSION)
    }

    fn kn_ok(&self) -> bool {
        self.kn.as_deref() == Some(KN_PACK_VERSION)
    }
}

impl RenderResult {
    /// Hold the result for review. A failed render keeps its stronger status.
    pub fn add_review_warnings(&mut self, warnings: Vec<RenderWarning>) {
        if warnings.is_empty() {
            return;
        }
        self.warnings.extend(warnings);
        if self.status == RenderStatus::Rendered {
            self.status = RenderStatus::NeedsReview;
        }
        self.automatic_insert_allowed = false;
    }
}

/// Optional recognition metadata. The renderer never trusts a single language label to decide
/// script: Devanagari and Kannada runs are resolved independently by script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RecognitionMetadata {
    /// Language label reported by the recognizer (BCP 47-ish, e.g. "hi", "en-US", "de").
    pub detected_language: Option<String>,
    /// Language hint Afterquill passed to the recognizer, when any.
    pub engine_hint: Option<SpokenLanguage>,
    /// True only when automatic detection ran for an Auto session but did not report any usable
    /// language label. Auto then routes to review instead of silently inserting.
    pub detection_unknown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderInput {
    pub text: String,
    pub preferences: ResolvedPreferences,
    #[serde(default)]
    pub metadata: RecognitionMetadata,
    /// Literal names that must never be altered (e.g. user's contacts or project names).
    #[serde(default)]
    pub known_names: Vec<String>,
    /// Active glossary terms that must survive rendering and rewrites unchanged.
    #[serde(default)]
    pub glossary_terms: Vec<String>,
    #[serde(default)]
    pub pack_versions: PackVersions,
}

impl RenderInput {
    pub fn new(text: impl Into<String>, preferences: ResolvedPreferences) -> Self {
        Self {
            text: text.into(),
            preferences,
            metadata: RecognitionMetadata::default(),
            known_names: Vec::new(),
            glossary_terms: Vec::new(),
            pack_versions: PackVersions::builtin(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RenderStatus {
    /// Clean render with no warnings or errors; automatic insertion is permitted.
    Rendered,
    /// Rendered, but a human must review before insertion (e.g. ambiguous script mismatch).
    NeedsReview,
    /// Any conversion/validation error; `rendered` equals the original for safe fallback.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MappingKind {
    Preserved,
    Protected,
    Lexicon,
    Transliterated,
}

/// Source-to-output span mapping. Offsets are UTF-8 byte offsets; the text copies make the
/// mapping easy to consume from the desktop UI without recomputing byte offsets in UTF-16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderMapping {
    pub source_start: usize,
    pub source_end: usize,
    pub output_start: usize,
    pub output_end: usize,
    pub kind: MappingKind,
    pub source_text: String,
    pub output_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RenderWarningCode {
    AmbiguousScriptMismatch,
    UnsupportedLanguage,
    LanguageNotIdentified,
    /// The bundled speech model is known or suspected to be unreliable for this language.
    ExperimentalLanguage,
    /// The recognizer looped or returned no words at all.
    GarbledTranscript,
    /// English was asked for, but this is still the spoken language.
    TranslationFailed,
    /// Some of the recording was not transcribed, or a weaker model had to do it.
    IncompleteTranscript,
}

impl RenderWarningCode {
    /// About the dictation, not the rendering: a new rendering must keep the warning, and even a
    /// failed one must open Review.
    pub fn is_about_dictation(self) -> bool {
        matches!(self, RenderWarningCode::TranslationFailed | RenderWarningCode::IncompleteTranscript)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderWarning {
    pub code: RenderWarningCode,
    pub message: String,
    /// Optional byte range in the original text the warning refers to.
    pub source_range: Option<[usize; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RenderErrorCode {
    MissingPack,
    UnsupportedCharacter,
    ProtectedSpanMutation,
    UnconvertedScript,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderError {
    pub code: RenderErrorCode,
    pub message: String,
    pub source_range: Option<[usize; 2]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderResult {
    /// The immutable recognition text, preserved for Original view and fallback insertion.
    pub original: String,
    /// The rendered text, or `original` when `status == Failed`.
    pub rendered: String,
    pub status: RenderStatus,
    pub mappings: Vec<RenderMapping>,
    pub warnings: Vec<RenderWarning>,
    pub errors: Vec<RenderError>,
    pub preferences: ResolvedPreferences,
    pub pack_versions: PackVersions,
    pub lexicon_versions: LexiconVersions,
    /// True only for a clean render. Failures and review warnings never auto-insert.
    pub automatic_insert_allowed: bool,
    /// The original transcript is always available for explicit insertion/copy.
    pub fallback_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LexiconVersions {
    pub hi: String,
    pub kn: String,
}

impl LexiconVersions {
    pub fn builtin() -> Self {
        Self {
            hi: HI_LEXICON_VERSION.to_string(),
            kn: KN_LEXICON_VERSION.to_string(),
        }
    }
}

struct MappingOut {
    mappings: Vec<RenderMapping>,
    errors: Vec<RenderError>,
}

fn emit_mapping(
    out: &mut MappingOut,
    rendered: &str,
    output_start: usize,
    source_range: (usize, usize),
    kind: MappingKind,
    source_text: &str,
    output_text: &str,
) {
    out.mappings.push(RenderMapping {
        source_start: source_range.0,
        source_end: source_range.1,
        output_start,
        output_end: rendered.len(),
        kind,
        source_text: source_text.to_string(),
        output_text: output_text.to_string(),
    });
}

fn push_region(
    out: &mut MappingOut,
    rendered: &mut String,
    text: &str,
    range: (usize, usize),
    kind: MappingKind,
) {
    if range.0 >= range.1 {
        return;
    }
    let slice = &text[range.0..range.1];
    let out_start = rendered.len();
    rendered.push_str(slice);
    emit_mapping(out, rendered, out_start, range, kind, slice, slice);
}

/// Non-empty language label reported by the recognizer.
fn detected_label(input: &RenderInput) -> Option<&str> {
    input
        .metadata
        .detected_language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The explicit spoken language, or for Auto the supported language the recognizer reported.
fn effective_language(input: &RenderInput) -> Option<SpokenLanguage> {
    match input.preferences.spoken_language {
        SpokenLanguage::Auto => detected_label(input).and_then(SpokenLanguage::from_bcp47),
        explicit => Some(explicit),
    }
}

fn compute_warnings(input: &RenderInput) -> Vec<RenderWarning> {
    let mut warnings = Vec::new();
    let text = input.text.as_str();
    let prefs = &input.preferences;

    let has_latin = text.chars().any(|c| c.is_ascii_alphabetic());
    let has_any_letter = text.chars().any(|c| c.is_alphabetic());
    let scripts = non_latin_scripts(text);

    let detected_label = detected_label(input);
    let auto = prefs.spoken_language == SpokenLanguage::Auto;
    // Script validation uses the effective spoken language: the explicit selection, or for Auto
    // a supported detector label propagated from the local recognizer. This prevents e.g. a
    // Kannada-labeled Auto result containing Devanagari from looking clean and auto-inserting.
    let effective_language = effective_language(input);

    if let Some(language) = effective_language {
        let name = language.display_name();
        let expected = language.native_scripts();
        let unexpected: Vec<&str> = scripts
            .iter()
            .filter(|script| !expected.contains(script))
            .map(|script| script.display_name())
            .collect();

        // Hindi and Kannada can be Romanized on purpose, so Latin text is only a mismatch when
        // their native script is selected. Other non-Latin languages have no Romanized output.
        let expects_native_script = match language {
            SpokenLanguage::Hi => prefs.hi_script == ScriptPreference::Native,
            SpokenLanguage::Kn => prefs.kn_script == ScriptPreference::Native,
            _ => !expected.contains(&WritingScript::Latin),
        };
        let missing_native_script = expects_native_script
            && has_any_letter
            && !scripts.iter().any(|script| expected.contains(script));

        if missing_native_script {
            let seen = if unexpected.is_empty() || has_latin {
                "Latin-script text".to_string()
            } else {
                format!("{}-script text", unexpected.join(" and "))
            };
            let setting = match language {
                SpokenLanguage::Hi => Some(("native Devanagari", "Latin-to-Devanagari")),
                SpokenLanguage::Kn => Some(("native Kannada script", "Latin-to-Kannada")),
                _ => None,
            };
            let lead = match (setting, auto) {
                (Some((script, _)), true) => format!(
                    "Automatic detection reported {name} with {script} selected, but the recognizer returned"
                ),
                (Some((script, _)), false) => {
                    format!("{name} is set to {script}, but the recognizer returned")
                }
                (None, true) => {
                    format!("Automatic detection reported {name}, but the recognizer returned")
                }
                (None, false) => format!("{name} is selected, but the recognizer returned"),
            };
            let conversion = setting.map_or("script", |(_, conversion)| conversion);
            warnings.push(RenderWarning {
                code: RenderWarningCode::AmbiguousScriptMismatch,
                message: format!(
                    "{lead} {seen}. It was left unchanged for review; Afterquill does not guess a {conversion} conversion."
                ),
                source_range: Some([0, text.len()]),
            });
        } else if !unexpected.is_empty() {
            // An explicit language hint (or a supported Auto detector label) must not silently
            // accept a different native script. This is the real-world Kannada failure mode where
            // a small multilingual Whisper model answers in Devanagari: keep the text, but force
            // review instead of auto-inserting or treating it as Kannada.
            let lead = if auto {
                format!("Automatic detection reported {name}, but the transcript contains")
            } else {
                format!("{name} is selected, but the transcript contains")
            };
            warnings.push(RenderWarning {
                code: RenderWarningCode::AmbiguousScriptMismatch,
                message: format!(
                    "{lead} {}-script text. Afterquill left it unchanged for review; check the spoken language or review the original transcript.",
                    unexpected.join(" and ")
                ),
                source_range: Some([0, text.len()]),
            });
        }
    }

    if auto {
        match detected_label {
            Some(detected) => {
                if effective_language.is_none() {
                    warnings.push(RenderWarning {
                        code: RenderWarningCode::UnsupportedLanguage,
                        message: format!(
                            "The recognizer reported language \"{detected}\", which is outside Afterquill's supported dictation languages. Review the text and choose a spoken language if needed."
                        ),
                        source_range: Some([0, text.len()]),
                    });
                }
            }
            None => {
                if input.metadata.detection_unknown {
                    warnings.push(RenderWarning {
                        code: RenderWarningCode::LanguageNotIdentified,
                        message: "Automatic language detection did not report a language for this dictation. Afterquill kept the transcript for review instead of inserting it automatically; choose a spoken language or insert explicitly.".into(),
                        source_range: Some([0, text.len()]),
                    });
                }
            }
        }
    }
    warnings
}

/// True when recognizer output has no words, or is mostly one short sound repeated. Whisper does
/// both when it cannot follow the speech (", , , ," or "ರ್ಯಾರ್ಯಾರ್ಯಾ").
pub fn is_garbled_transcript(text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    if !text.chars().any(char::is_alphanumeric) {
        return true;
    }
    // Digits are left out so long round numbers never count as a loop.
    let sounds: Vec<char> = text
        .chars()
        .filter(|c| crate::lang::continues_word(*c) && !c.is_numeric())
        .collect();
    const MIN_REPEATS: usize = 8;
    const MAX_PERIOD: usize = 12;
    (1..=MAX_PERIOD).any(|period| {
        let mut run = 0usize;
        let mut longest = 0usize;
        for i in period..sounds.len() {
            run = if sounds[i] == sounds[i - period] { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        let covered = longest + period;
        longest > 0 && covered >= MIN_REPEATS * period && covered * 2 >= sounds.len()
    })
}

/// How a speech result was made. The same words deserve different trust from different models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechPath {
    Transcribed { large_model: bool },
    /// Whisper wrote English directly from the audio.
    WhisperTranslated { large_model: bool },
    /// The transcript was translated afterwards by the local translation model. In our checks it
    /// was fluent but lost numbers and small words, so a person always reads it first.
    TextTranslated,
}

impl SpeechPath {
    fn is_reliable_for(self, language: SpokenLanguage) -> bool {
        match self {
            SpeechPath::WhisperTranslated { large_model: true } => language.large_translation_is_reliable(),
            SpeechPath::WhisperTranslated { large_model: false } => language.speech_is_reliable(true),
            SpeechPath::TextTranslated => false,
            SpeechPath::Transcribed { large_model: true } => language.large_speech_is_reliable(),
            SpeechPath::Transcribed { large_model: false } => language.speech_is_reliable(false),
        }
    }
}

/// Reasons a person must read this speech result before it reaches another app. Script checks
/// cannot catch these: a wrong translation is fluent English and looped Kannada is still Kannada.
/// Only for recognized speech; typed text has no recognizer to doubt.
pub fn speech_quality_warnings(
    text: &str,
    spoken: SpokenLanguage,
    detected_language: Option<&str>,
    path: SpeechPath,
) -> Vec<RenderWarning> {
    let mut warnings = Vec::new();
    let range = Some([0, text.len()]);
    if is_garbled_transcript(text) {
        warnings.push(RenderWarning {
            code: RenderWarningCode::GarbledTranscript,
            message: "The speech model could not make out this dictation. Nothing was inserted; try again or choose your spoken language.".into(),
            source_range: range,
        });
    }
    let language = match spoken {
        SpokenLanguage::Auto => detected_language.and_then(SpokenLanguage::from_bcp47),
        explicit => Some(explicit),
    };
    let unreliable = match language {
        Some(language) => !path.is_reliable_for(language),
        None => path == SpeechPath::TextTranslated,
    };
    if unreliable {
        let name = language.map_or("speech", SpokenLanguage::display_name);
        let message = if !matches!(path, SpeechPath::Transcribed { .. }) {
            format!("Translation from {name} is experimental and can change your meaning. Check the English before you insert it.")
        } else {
            format!("{name} dictation is experimental and often wrong with the current speech model. Check the text before you insert it.")
        };
        warnings.push(RenderWarning {
            code: RenderWarningCode::ExperimentalLanguage,
            message,
            source_range: range,
        });
    }
    warnings
}

/// Render recognized text according to resolved preferences. Deterministic and offline.
pub fn render_transcript(input: &RenderInput) -> RenderResult {
    let text = input.text.as_str();
    let prefs = &input.preferences;
    let warnings = compute_warnings(input);
    let spans: Vec<ProtectedSpan> =
        find_protected_spans(text, &input.known_names, &input.glossary_terms);

    // The Hindi renderer must never respell Marathi or Nepali when the user chose them. A detector
    // label is weaker evidence: Whisper confuses short Hindi clips with both, so Hinglish still
    // applies there and `speech_quality_warnings` sends the result to review.
    let need_hi = prefs.hi_script == ScriptPreference::Romanized
        && !prefs.spoken_language.is_non_hindi_devanagari();
    let need_kn = prefs.kn_script == ScriptPreference::Romanized;
    let hi_pack_ok = input.pack_versions.hi_ok();
    let kn_pack_ok = input.pack_versions.kn_ok();

    let mut rendered = String::with_capacity(text.len());
    let mut out = MappingOut {
        mappings: Vec::new(),
        errors: Vec::new(),
    };
    let mut missing_reported = [false, false];

    let mut idx = 0usize;
    let mut pending_start = 0usize;
    let mut span_i = 0usize;
    let mut guard = 0usize;

    while idx < text.len() {
        guard += 1;
        if guard > text.len() * 4 + 16 {
            break; // defensive; iteration always advances by at least one char
        }
        // Emit a protected span verbatim when we reach its start.
        if span_i < spans.len() && idx == spans[span_i].start {
            push_region(&mut out, &mut rendered, text, (pending_start, idx), MappingKind::Preserved);
            let sp = &spans[span_i];
            push_region(
                &mut out,
                &mut rendered,
                text,
                (sp.start, sp.end),
                MappingKind::Protected,
            );
            idx = sp.end;
            pending_start = idx;
            span_i += 1;
            continue;
        }

        let ch = text[idx..].chars().next().expect("char boundary");
        // A joiner continues a run but never starts one: Urdu, Malayalam and others use it too.
        let active: Option<IndicScript> = if is_joiner(ch) {
            None
        } else if need_hi && is_devanagari_run_char(ch) {
            Some(IndicScript::Devanagari)
        } else if need_kn && is_kannada_run_char(ch) {
            Some(IndicScript::Kannada)
        } else {
            None
        };

        if let Some(script) = active {
            let limit = spans.get(span_i).map(|s| s.start).unwrap_or(text.len());
            let run_start = idx;
            let mut run_end = idx;
            while run_end < limit {
                let c = text[run_end..].chars().next().expect("char boundary");
                let is_run = match script {
                    IndicScript::Devanagari => is_devanagari_run_char(c),
                    IndicScript::Kannada => is_kannada_run_char(c),
                };
                if !is_run {
                    break;
                }
                run_end += c.len_utf8();
            }
            if run_end == run_start {
                idx += ch.len_utf8();
                continue;
            }
            push_region(&mut out, &mut rendered, text, (pending_start, run_start), MappingKind::Preserved);
            let run = &text[run_start..run_end];
            let pack_ok = match script {
                IndicScript::Devanagari => hi_pack_ok,
                IndicScript::Kannada => kn_pack_ok,
            };
            let pack_slot = match script {
                IndicScript::Devanagari => 0,
                IndicScript::Kannada => 1,
            };
            if !pack_ok {
                if !missing_reported[pack_slot] {
                    missing_reported[pack_slot] = true;
                    let (name, expected) = match script {
                        IndicScript::Devanagari => ("Hindi", HI_PACK_VERSION),
                        IndicScript::Kannada => ("Kannada", KN_PACK_VERSION),
                    };
                    out.errors.push(RenderError {
                        code: RenderErrorCode::MissingPack,
                        message: format!(
                            "{name} Romanized rendering needs renderer pack {expected}, which is missing or incompatible. The original text was retained."
                        ),
                        source_range: Some([run_start, run_end]),
                    });
                }
                push_region(&mut out, &mut rendered, text, (run_start, run_end), MappingKind::Preserved);
            } else {
                match transliterate_word(run, script) {
                    Ok(result) => {
                        let kind = if result.from_lexicon {
                            MappingKind::Lexicon
                        } else {
                            MappingKind::Transliterated
                        };
                        let out_start = rendered.len();
                        rendered.push_str(&result.output);
                        emit_mapping(
                            &mut out,
                            &rendered,
                            out_start,
                            (run_start, run_end),
                            kind,
                            run,
                            &result.output,
                        );
                    }
                    Err(err) => {
                        let (ch_opt, msg) = match err {
                            TranslitError::UnsupportedChar(c) => (
                                Some(c),
                                format!(
                                    "{} Romanized rendering stopped at unsupported character U+{:04X} ({c}). The original text was retained.",
                                    script_title(script),
                                    c as u32
                                ),
                            ),
                            TranslitError::Empty => (
                                None,
                                format!(
                                    "{} Romanized rendering found an empty script run. The original text was retained.",
                                    script_title(script)
                                ),
                            ),
                        };
                        let _ = ch_opt;
                        out.errors.push(RenderError {
                            code: RenderErrorCode::UnsupportedCharacter,
                            message: msg,
                            source_range: Some([run_start, run_end]),
                        });
                        // Fallback text for this run; the final result will still return the
                        // complete original when any error is present.
                        push_region(&mut out, &mut rendered, text, (run_start, run_end), MappingKind::Preserved);
                    }
                }
            }
            idx = run_end;
            pending_start = idx;
            continue;
        }

        idx += ch.len_utf8();
    }
    push_region(&mut out, &mut rendered, text, (pending_start, text.len()), MappingKind::Preserved);

    // 1. Validate protected spans against the produced output/mappings.
    for sp in &spans {
        let source_slice = &text[sp.start..sp.end];
        let found = out.mappings.iter().any(|m| {
            m.kind == MappingKind::Protected
                && m.source_start == sp.start
                && m.source_end == sp.end
                && m.output_start <= m.output_end
                && m.output_end <= rendered.len()
                && rendered
                    .get(m.output_start..m.output_end)
                    .is_some_and(|o| o == source_slice)
        });
        if !found {
            out.errors.push(RenderError {
                code: RenderErrorCode::ProtectedSpanMutation,
                message: format!(
                    "Protected span \"{source_slice}\" was not preserved exactly. The original text was retained instead of inserting an unexpected change."
                ),
                source_range: Some([sp.start, sp.end]),
            });
        }
    }

    // 2. Validate that no active-script letters remain outside protected spans.
    if need_hi && hi_pack_ok {
        check_residual(&rendered, &out.mappings, IndicScript::Devanagari, &mut out.errors);
    }
    if need_kn && kn_pack_ok {
        check_residual(&rendered, &out.mappings, IndicScript::Kannada, &mut out.errors);
    }

    let failed = !out.errors.is_empty();
    let fallback_mappings: Vec<RenderMapping>;
    let (final_rendered, final_mappings, status) = if failed {
        fallback_mappings = baseline_mappings(text, &spans);
        (text.to_string(), fallback_mappings, RenderStatus::Failed)
    } else if !warnings.is_empty() {
        (rendered, out.mappings, RenderStatus::NeedsReview)
    } else {
        (rendered, out.mappings, RenderStatus::Rendered)
    };

    RenderResult {
        original: text.to_string(),
        rendered: final_rendered,
        status,
        mappings: final_mappings,
        warnings,
        errors: out.errors,
        preferences: prefs.clone(),
        pack_versions: input.pack_versions.clone(),
        lexicon_versions: LexiconVersions::builtin(),
        automatic_insert_allowed: status == RenderStatus::Rendered,
        fallback_available: true,
    }
}

fn script_title(script: IndicScript) -> &'static str {
    match script {
        IndicScript::Devanagari => "Hindi",
        IndicScript::Kannada => "Kannada",
    }
}

fn check_residual(
    rendered: &str,
    mappings: &[RenderMapping],
    script: IndicScript,
    errors: &mut Vec<RenderError>,
) {
    for m in mappings {
        if m.kind == MappingKind::Protected {
            continue;
        }
        let Some(slice) = rendered.get(m.output_start..m.output_end) else {
            continue;
        };
        let offending = slice.chars().find(|c| match script {
            IndicScript::Devanagari => crate::lang::is_devanagari_letter(*c),
            IndicScript::Kannada => crate::lang::is_kannada_letter(*c),
        });
        if let Some(c) = offending {
            let offset_in_slice = slice[..slice.find(c).unwrap_or(0)].len();
            let offset = m.output_start + offset_in_slice;
            errors.push(RenderError {
                code: RenderErrorCode::UnconvertedScript,
                message: format!(
                    "{} Romanized rendering left U+{:04X} ({c}) in the output. The original text was retained for review.",
                    script_title(script),
                    c as u32
                ),
                source_range: Some([m.source_start, m.source_end]),
            });
            let _ = offset;
        }
    }
}

/// Identity mappings for text that is returned unchanged, with protected spans marked.
pub fn baseline_mappings(text: &str, protected: &[ProtectedSpan]) -> Vec<RenderMapping> {
    identity_spans(text, protected)
        .into_iter()
        .map(|(start, end, is_protected)| RenderMapping {
            source_start: start,
            source_end: end,
            output_start: start,
            output_end: end,
            kind: if is_protected {
                MappingKind::Protected
            } else {
                MappingKind::Preserved
            },
            source_text: text[start..end].to_string(),
            output_text: text[start..end].to_string(),
        })
        .collect()
}

/// Canonical acceptance fixtures from PLAN.md. Used by tests, CLI and UI preview generation.
pub struct FixtureCase {
    pub id: &'static str,
    pub input: &'static str,
    pub spoken_language: SpokenLanguage,
    pub hi_script: ScriptPreference,
    pub kn_script: ScriptPreference,
    pub expected: &'static str,
}

pub fn acceptance_fixtures() -> Vec<FixtureCase> {
    use ScriptPreference::{Native, Romanized};
    use SpokenLanguage::Auto;
    vec![
        FixtureCase {
            id: "hi-native-question",
            input: "क्या कर रहे हो?",
            spoken_language: Auto,
            hi_script: Native,
            kn_script: Native,
            expected: "क्या कर रहे हो?",
        },
        FixtureCase {
            id: "hi-romanized-question",
            input: "क्या कर रहे हो?",
            spoken_language: Auto,
            hi_script: Romanized,
            kn_script: Native,
            expected: "kya kar rahe ho?",
        },
        FixtureCase {
            id: "hinglish-mixed",
            input: "भाई कल meeting है, please join at 5 PM.",
            spoken_language: Auto,
            hi_script: Romanized,
            kn_script: Native,
            expected: "bhai kal meeting hai, please join at 5 PM.",
        },
        FixtureCase {
            id: "kn-native-mixed",
            input: "ನಾಳೆ meeting ಇದೆ, please join.",
            spoken_language: Auto,
            hi_script: Native,
            kn_script: Native,
            expected: "ನಾಳೆ meeting ಇದೆ, please join.",
        },
        FixtureCase {
            id: "kanglish-mixed",
            input: "ನಾಳೆ meeting ಇದೆ, please join.",
            spoken_language: Auto,
            hi_script: Native,
            kn_script: Romanized,
            expected: "naale meeting ide, please join.",
        },
        FixtureCase {
            id: "protected-identifier-url",
            input: "कल send PR_42 to https://example.com",
            spoken_language: Auto,
            hi_script: Romanized,
            kn_script: Native,
            expected: "kal send PR_42 to https://example.com",
        },
        FixtureCase {
            id: "latin-left-intact-question",
            input: "kya kar rahe ho??",
            spoken_language: Auto,
            hi_script: Romanized,
            kn_script: Native,
            expected: "kya kar rahe ho??",
        },
        FixtureCase {
            id: "spanish-accents-intact",
            input: "¿Cómo estás?",
            spoken_language: Auto,
            hi_script: Romanized,
            kn_script: Romanized,
            expected: "¿Cómo estás?",
        },
        FixtureCase {
            id: "french-accents-intact",
            input: "Ça va déjà bien.",
            spoken_language: Auto,
            hi_script: Romanized,
            kn_script: Romanized,
            expected: "Ça va déjà bien.",
        },
        FixtureCase {
            id: "english-time-intact",
            input: "Meet Alex at 10:30.",
            spoken_language: Auto,
            hi_script: Romanized,
            kn_script: Romanized,
            expected: "Meet Alex at 10:30.",
        },
    ]
}

pub fn render_fixture(case: &FixtureCase) -> RenderResult {
    let prefs = ResolvedPreferences::global(&crate::prefs::GlobalPreferences::new(
        case.spoken_language,
        case.hi_script,
        case.kn_script,
    ));
    render_transcript(&RenderInput::new(case.input, prefs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::{AppOverride, AppOverrideMap, GlobalPreferences, PreferenceOverride};
    use crate::protect::ProtectedKind;

    fn prefs(
        spoken: SpokenLanguage,
        hi: ScriptPreference,
        kn: ScriptPreference,
    ) -> ResolvedPreferences {
        ResolvedPreferences::global(&GlobalPreferences::new(spoken, hi, kn))
    }

    fn render(text: &str, spoken: SpokenLanguage, hi: ScriptPreference, kn: ScriptPreference) -> RenderResult {
        render_transcript(&RenderInput::new(text, prefs(spoken, hi, kn)))
    }

    #[test]
    fn all_plan_acceptance_fixtures_pass() {
        let cases = acceptance_fixtures();
        assert_eq!(cases.len(), 10);
        for case in &cases {
            let result = render_fixture(case);
            assert_eq!(
                result.rendered, case.expected,
                "fixture {} produced wrong output",
                case.id
            );
            assert_eq!(result.status, RenderStatus::Rendered, "fixture {} status", case.id);
            assert!(result.errors.is_empty(), "fixture {} errors: {:?}", case.id, result.errors);
            assert!(result.warnings.is_empty(), "fixture {} warnings: {:?}", case.id, result.warnings);
            assert!(result.automatic_insert_allowed);
        }
    }

    #[test]
    fn repeated_rendering_is_deterministic_and_original_is_immutable() {
        let case = &acceptance_fixtures()[2];
        let prefs = prefs(case.spoken_language, case.hi_script, case.kn_script);
        let input = RenderInput::new(case.input, prefs);
        let first = render_transcript(&input);
        let second = render_transcript(&input);
        assert_eq!(first, second);
        assert_eq!(first.original, "भाई कल meeting है, please join at 5 PM.");
        assert_eq!(input.text, first.original);
        assert_ne!(first.rendered, first.original);
    }

    #[test]
    fn all_switch_combinations_under_auto_and_explicit_languages() {
        let hinglish = "भाई कल meeting है, please join at 5 PM.";
        let kanglish = "ನಾಳೆ meeting ಇದೆ, please join.";
        let both = "भाई कल meeting है और ನಾಳೆ meeting ಇದೆ.";
        for spoken in SpokenLanguage::ALL {
            for hi_native in [true, false] {
                for kn_native in [true, false] {
                    let hi = if hi_native { ScriptPreference::Native } else { ScriptPreference::Romanized };
                    let kn = if kn_native { ScriptPreference::Native } else { ScriptPreference::Romanized };
                    // Hindi spelling rules never apply to Marathi or Nepali Devanagari.
                    let hi_stays_native = hi_native || spoken.is_non_hindi_devanagari();
                    let expected_hi = if hi_stays_native {
                        hinglish.to_string()
                    } else {
                        "bhai kal meeting hai, please join at 5 PM.".to_string()
                    };
                    let got = render(hinglish, spoken, hi, kn);
                    assert_eq!(got.rendered, expected_hi, "spoken={spoken:?} hi={hi:?} kn={kn:?}");
                    assert!(got.errors.is_empty());
                    // Devanagari is only clean under Auto and the languages written in it; any
                    // other explicit language flags an unexpected-script review warning.
                    let hinglish_clean = matches!(
                        spoken,
                        SpokenLanguage::Auto | SpokenLanguage::Hi | SpokenLanguage::Mr | SpokenLanguage::Ne
                    );
                    assert_eq!(
                        got.status,
                        if hinglish_clean { RenderStatus::Rendered } else { RenderStatus::NeedsReview },
                        "hinglish spoken={spoken:?} hi={hi:?} kn={kn:?}"
                    );
                    if spoken == SpokenLanguage::Hi && hi == ScriptPreference::Romanized {
                        assert!(got.rendered.contains("bhai kal meeting hai"), "explicit Hindi + Romanized still converts in place");
                    }

                    let expected_kn = if kn_native {
                        kanglish.to_string()
                    } else {
                        "naale meeting ide, please join.".to_string()
                    };
                    let got = render(kanglish, spoken, hi, kn);
                    assert_eq!(got.rendered, expected_kn, "spoken={spoken:?} hi={hi:?} kn={kn:?}");
                    assert!(got.errors.is_empty());
                    // Explicit Kannada with native preference and Latin-only text warns; explicit
                    // Hindi plus Kannada-script text also warns. Auto and explicit Kannada stay clean.
                    let kanglish_clean = matches!(spoken, SpokenLanguage::Auto | SpokenLanguage::Kn);
                    assert_eq!(
                        got.status,
                        if kanglish_clean { RenderStatus::Rendered } else { RenderStatus::NeedsReview },
                        "kanglish spoken={spoken:?} hi={hi:?} kn={kn:?}"
                    );

                    let got = render(both, spoken, hi, kn);
                    // Independent resolution within one utterance, even with one language label.
                    let rendered = got.rendered;
                    if hi_stays_native {
                        assert!(rendered.contains("भाई कल meeting है"), "{rendered}");
                    } else {
                        assert!(rendered.contains("bhai kal meeting hai"), "{rendered}");
                    }
                    if kn_native {
                        assert!(rendered.contains("ನಾಳೆ meeting ಇದೆ"), "{rendered}");
                    } else {
                        assert!(rendered.contains("naale meeting ide"), "{rendered}");
                    }
                    assert!(got.errors.is_empty(), "spoken={spoken:?} hi={hi:?} kn={kn:?}: {:?}", got.errors);
                }
            }
        }
    }

    #[test]
    fn english_and_latin_text_is_never_transliterated_twice() {
        for (text, expected) in [
            ("Meet Alex at 10:30.", "Meet Alex at 10:30."),
            ("¿Cómo estás?", "¿Cómo estás?"),
            ("Ça va déjà bien.", "Ça va déjà bien."),
            ("kya kar rahe ho??", "kya kar rahe ho??"),
            ("Please join at 5 PM.", "Please join at 5 PM."),
        ] {
            let got = render(text, SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Romanized);
            assert_eq!(got.rendered, expected);
        }
    }

    #[test]
    fn protected_spans_are_mapped_and_unchanged() {
        let text = "कल send PR_42 to https://example.com/a?b=1 and mail ops@example.com about Shivaji at 5:30, also see project_name.";
        let result = render_transcript(&RenderInput {
            text: text.into(),
            preferences: prefs(SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Native),
            metadata: RecognitionMetadata::default(),
            known_names: vec!["Shivaji".into()],
            glossary_terms: vec![],
            pack_versions: PackVersions::builtin(),
        });
        assert_eq!(result.status, RenderStatus::Rendered, "{:?}", result.errors);
        assert!(result.rendered.starts_with("kal send PR_42 to https://example.com/a?b=1"));
        assert!(result.rendered.contains("ops@example.com"));
        assert!(result.rendered.contains("Shivaji"));
        assert!(result.rendered.contains("5:30"));
        assert!(result.rendered.contains("project_name"));
        let protected: Vec<&str> = result
            .mappings
            .iter()
            .filter(|m| m.kind == MappingKind::Protected)
            .map(|m| m.source_text.as_str())
            .collect();
        for expected in ["PR_42", "https://example.com/a?b=1", "ops@example.com", "Shivaji", "5:30", "project_name"] {
            assert!(protected.contains(&expected), "missing protected {expected}: {protected:?}");
        }
        // Mapping output ranges must round-trip to the rendered text.
        for m in &result.mappings {
            assert_eq!(&result.rendered[m.output_start..m.output_end], m.output_text);
            assert_eq!(&result.original[m.source_start..m.source_end], m.source_text);
        }
    }

    #[test]
    fn protected_native_literal_name_is_not_transliterated() {
        let prefs = prefs(SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Native);
        let mut input = RenderInput::new("कल शिवाजी मिलेंगे", prefs);
        input.known_names = vec!["शिवाजी".into()];
        let result = render_transcript(&input);
        assert_eq!(result.status, RenderStatus::Rendered, "{:?}", result.errors);
        assert_eq!(result.rendered, "kal शिवाजी milenge");
        assert!(result.mappings.iter().any(|m| m.kind == MappingKind::Protected && m.source_text == "शिवाजी"));
    }

    #[test]
    fn missing_or_incompatible_pack_retains_original() {
        let mut input = RenderInput::new(
            "क्या कर रहे हो?",
            prefs(SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Native),
        );
        input.pack_versions = PackVersions::missing_all();
        let result = render_transcript(&input);
        assert_eq!(result.status, RenderStatus::Failed);
        assert_eq!(result.rendered, result.original);
        assert!(!result.automatic_insert_allowed);
        assert!(result.errors.iter().any(|e| e.code == RenderErrorCode::MissingPack));
        assert!(result.fallback_available);

        // A Latin-only transcript needs no Hindi pack, so a missing pack must not break it.
        let mut latin = RenderInput::new(
            "Please join at 5 PM.",
            prefs(SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Native),
        );
        latin.pack_versions = PackVersions::missing_all();
        let latin_result = render_transcript(&latin);
        assert_eq!(latin_result.status, RenderStatus::Rendered);
        assert_eq!(latin_result.rendered, "Please join at 5 PM.");

        // Incompatible version is treated as missing.
        let mut wrong = RenderInput::new(
            "ಕಲ",
            prefs(SpokenLanguage::Auto, ScriptPreference::Native, ScriptPreference::Romanized),
        );
        wrong.pack_versions.kn = Some("kn-renderer-0.9.0".into());
        let wrong_result = render_transcript(&wrong);
        assert_eq!(wrong_result.status, RenderStatus::Failed);
        assert!(wrong_result.errors.iter().any(|e| e.code == RenderErrorCode::MissingPack));
    }

    #[test]
    fn unsupported_character_fails_closed_with_original_retained() {
        // U+0952 DEVANAGARI STRESS SIGN ANUDATTA inside a run.
        let result = render(
            "कल क॒",
            SpokenLanguage::Auto,
            ScriptPreference::Romanized,
            ScriptPreference::Native,
        );
        assert_eq!(result.status, RenderStatus::Failed);
        assert_eq!(result.rendered, "कल क॒");
        assert!(!result.automatic_insert_allowed);
        assert!(result.errors.iter().any(|e| e.code == RenderErrorCode::UnsupportedCharacter));
        assert!(result.fallback_available);
    }

    #[test]
    fn ambiguous_script_mismatch_warns_for_review_and_does_not_guess() {
        // Spoken Hindi + native script preference, but ASR returned Latin.
        let result = render(
            "kya kar rahe ho?",
            SpokenLanguage::Hi,
            ScriptPreference::Native,
            ScriptPreference::Native,
        );
        assert_eq!(result.status, RenderStatus::NeedsReview);
        assert_eq!(result.rendered, "kya kar rahe ho?");
        assert!(!result.automatic_insert_allowed);
        assert!(result.warnings.iter().any(|w| w.code == RenderWarningCode::AmbiguousScriptMismatch));

        // Same preference, but Romanized selected: Latin input is expected and clean.
        let clean = render(
            "kya kar rahe ho?",
            SpokenLanguage::Hi,
            ScriptPreference::Romanized,
            ScriptPreference::Native,
        );
        assert_eq!(clean.status, RenderStatus::Rendered);
        assert!(clean.warnings.is_empty());

        // Spoken Kannada + native script preference, ASR returned Latin.
        let kn = render(
            "naale meeting ide",
            SpokenLanguage::Kn,
            ScriptPreference::Native,
            ScriptPreference::Native,
        );
        assert_eq!(kn.status, RenderStatus::NeedsReview);
        assert_eq!(kn.rendered, "naale meeting ide");

        // Explicit Hindi native with actual Devanagari is clean; with Kannada-only it warns.
        let ok = render("नमस्ते", SpokenLanguage::Hi, ScriptPreference::Native, ScriptPreference::Native);
        assert_eq!(ok.status, RenderStatus::Rendered);
        let wrong_script = render("ನಮಸ್ಕಾರ", SpokenLanguage::Hi, ScriptPreference::Native, ScriptPreference::Native);
        assert_eq!(wrong_script.status, RenderStatus::NeedsReview);
        assert_eq!(wrong_script.rendered, "ನಮಸ್ಕಾರ");
    }

    #[test]
    fn explicit_language_with_unexpected_native_script_warns_for_review() {
        // Whisper Small answered Kannada audio in Devanagari on our real smoke test. With
        // Kannada selected, that must never auto-insert: flag for review and keep it unchanged.
        let kn_deva = render(
            "नार्ले मीटिंगी दे, प्लीस जोइन",
            SpokenLanguage::Kn,
            ScriptPreference::Native,
            ScriptPreference::Romanized,
        );
        assert_eq!(kn_deva.status, RenderStatus::NeedsReview);
        assert_eq!(kn_deva.rendered, "नार्ले मीटिंगी दे, प्लीस जोइन");
        assert!(!kn_deva.automatic_insert_allowed);
        assert!(kn_deva
            .warnings
            .iter()
            .any(|w| w.code == RenderWarningCode::AmbiguousScriptMismatch && w.message.contains("Devanagari")));

        // Explicit Hindi with Kannada script, both script preferences.
        for hi_script in [ScriptPreference::Native, ScriptPreference::Romanized] {
            let got = render("ನಾಳೆ meeting ಇದೆ", SpokenLanguage::Hi, hi_script, ScriptPreference::Native);
            assert_eq!(got.status, RenderStatus::NeedsReview);
            assert_eq!(got.rendered, "ನಾಳೆ meeting ಇದೆ");
            assert!(!got.automatic_insert_allowed);
            assert!(got.warnings.iter().any(|w| w.code == RenderWarningCode::AmbiguousScriptMismatch));
        }

        // Explicit English/Spanish/French with native-script text is flagged, not auto-inserted.
        for lang in [SpokenLanguage::En, SpokenLanguage::Es, SpokenLanguage::Fr] {
            let got = render("नमस्ते", lang, ScriptPreference::Romanized, ScriptPreference::Romanized);
            assert_eq!(got.status, RenderStatus::NeedsReview, "{lang:?}");
            assert_eq!(got.rendered, "namaste"); // still rendered per enabled switches
            assert!(!got.automatic_insert_allowed);
            let latin = render("Hello there", lang, ScriptPreference::Native, ScriptPreference::Native);
            assert_eq!(latin.status, RenderStatus::Rendered);
        }

        // Auto keeps independent script rendering clean with no language-mismatch warning.
        let auto = render(
            "ನಾಳೆ meeting ಇದೆ",
            SpokenLanguage::Auto,
            ScriptPreference::Native,
            ScriptPreference::Romanized,
        );
        assert_eq!(auto.status, RenderStatus::Rendered);
        assert_eq!(auto.rendered, "naale meeting ide");
    }

    #[test]
    fn auto_detector_metadata_routes_unknown_or_unsupported_to_review() {
        let native = || prefs(SpokenLanguage::Auto, ScriptPreference::Native, ScriptPreference::Native);

        // Auto ran but the detector did not report any language: never auto-insert.
        let mut unknown = RenderInput::new("kuch samajh nahi aaya", native());
        unknown.metadata.detection_unknown = true;
        let result = render_transcript(&unknown);
        assert_eq!(result.status, RenderStatus::NeedsReview);
        assert_eq!(result.rendered, "kuch samajh nahi aaya");
        assert!(!result.automatic_insert_allowed);
        assert!(result.warnings.iter().any(|w| w.code == RenderWarningCode::LanguageNotIdentified));
        assert!(result.warnings.iter().all(|w| w.code != RenderWarningCode::UnsupportedLanguage));

        // Auto with a supported detector label stays clean when the script matches the label
        // (incl. regional forms and native hi/kn defaults).
        for (tag, text) in [
            ("en", "hello"),
            ("es-MX", "hola"),
            ("fr_FR", "bonjour"),
            ("hi-IN", "नमस्ते"),
            ("kn", "ನಮಸ್ಕಾರ"),
        ] {
            let mut ok = RenderInput::new(text, native());
            ok.metadata.detected_language = Some(tag.into());
            let clean = render_transcript(&ok);
            assert_eq!(clean.status, RenderStatus::Rendered, "tag {tag}");
            assert!(clean.warnings.is_empty(), "tag {tag}: {:?}", clean.warnings);
        }

        // Auto with an unsupported detector label warns UnsupportedLanguage and needs review.
        let mut unsupported = RenderInput::new("Goedemorgen", native());
        unsupported.metadata.detected_language = Some("nl-NL".into());
        let bad = render_transcript(&unsupported);
        assert_eq!(bad.status, RenderStatus::NeedsReview);
        assert!(bad.warnings.iter().any(|w| w.code == RenderWarningCode::UnsupportedLanguage));
        assert!(bad.warnings.iter().all(|w| w.code != RenderWarningCode::LanguageNotIdentified));

        // An explicit language hint does not depend on the Auto detector flag.
        let mut explicit = RenderInput::new(
            "hello",
            prefs(SpokenLanguage::En, ScriptPreference::Native, ScriptPreference::Native),
        );
        explicit.metadata.detection_unknown = true;
        assert_eq!(render_transcript(&explicit).status, RenderStatus::Rendered);
    }

    #[test]
    fn auto_unsupported_detected_language_warns_and_never_substitutes_english() {
        let mut input = RenderInput::new(
            "Goedemorgen",
            prefs(SpokenLanguage::Auto, ScriptPreference::Native, ScriptPreference::Native),
        );
        input.metadata.detected_language = Some("nl".into());
        let result = render_transcript(&input);
        assert_eq!(result.status, RenderStatus::NeedsReview);
        assert_eq!(result.rendered, "Goedemorgen");
        assert!(!result.automatic_insert_allowed);
        assert!(result.warnings.iter().any(|w| w.code == RenderWarningCode::UnsupportedLanguage));

        for (supported, text) in [
            ("en", "ok"),
            ("es-MX", "sí"),
            ("fr_FR", "oui"),
            ("hi-IN", "ठीक"),
            ("kn", "ಸರಿ"),
        ] {
            let mut ok_input = RenderInput::new(text, prefs(SpokenLanguage::Auto, ScriptPreference::Native, ScriptPreference::Native));
            ok_input.metadata.detected_language = Some(supported.into());
            let ok = render_transcript(&ok_input);
            assert!(ok.warnings.is_empty(), "{supported}: {:?}", ok.warnings);
        }
    }

    #[test]
    fn auto_detected_supported_label_drives_script_validation() {
        // Auto + detected Kannada + Devanagari output must never look clean / auto-insert.
        let native = || prefs(SpokenLanguage::Auto, ScriptPreference::Native, ScriptPreference::Native);
        let mut kn_deva = RenderInput::new("नमस्ते दुनिया", native());
        kn_deva.metadata.detected_language = Some("kn".into());
        let result = render_transcript(&kn_deva);
        assert_eq!(result.status, RenderStatus::NeedsReview);
        assert!(!result.automatic_insert_allowed);
        assert_eq!(result.rendered, "नमस्ते दुनिया");
        assert!(
            result.warnings.iter().any(|w| w.code == RenderWarningCode::AmbiguousScriptMismatch),
            "unexpected warnings: {:?}",
            result.warnings
        );

        // The same Devanagari text with a Romanized Kannada preference also warns (main match).
        let mut kn_deva_roman = RenderInput::new(
            "नमस्ते दुनिया",
            prefs(SpokenLanguage::Auto, ScriptPreference::Native, ScriptPreference::Romanized),
        );
        kn_deva_roman.metadata.detected_language = Some("kn-IN".into());
        let result = render_transcript(&kn_deva_roman);
        assert_eq!(result.status, RenderStatus::NeedsReview);
        assert!(result.warnings.iter().any(|w| w.code == RenderWarningCode::AmbiguousScriptMismatch));

        // Auto + detected Kannada + Latin text with a native-script preference is also a mismatch.
        let mut kn_latin = RenderInput::new("hello there", native());
        kn_latin.metadata.detected_language = Some("kn".into());
        assert_eq!(render_transcript(&kn_latin).status, RenderStatus::NeedsReview);

        // Auto + detected Hindi + Kannada output warns.
        let mut hi_knda = RenderInput::new("ನಮಸ್ಕಾರ", native());
        hi_knda.metadata.detected_language = Some("hi-IN".into());
        assert_eq!(render_transcript(&hi_knda).status, RenderStatus::NeedsReview);

        // Auto + detected English/Spanish/French + Devanagari or Kannada text warns.
        for label in ["en", "es-MX", "fr_FR"] {
            let mut latin_label = RenderInput::new("नमस्ते", native());
            latin_label.metadata.detected_language = Some(label.into());
            assert_eq!(render_transcript(&latin_label).status, RenderStatus::NeedsReview, "label {label}");
        }

        // Matching text stays clean for each supported Auto label.
        for (label, text) in [
            ("en", "hello"),
            ("es", "hola"),
            ("fr", "bonjour"),
            ("hi", "नमस्ते"),
            ("kn", "ನಮಸ್ಕಾರ"),
        ] {
            let mut ok = RenderInput::new(text, native());
            ok.metadata.detected_language = Some(label.into());
            let clean = render_transcript(&ok);
            assert_eq!(clean.status, RenderStatus::Rendered, "label {label}: {:?}", clean.warnings);
            assert!(clean.warnings.is_empty(), "label {label}: {:?}", clean.warnings);
        }
    }

    /// Native text for every language that only offers transcription in its own script.
    const NATIVE_ONLY_SAMPLES: [(SpokenLanguage, &str); 17] = [
        (SpokenLanguage::Bn, "আমি ভালো আছি।"),
        (SpokenLanguage::Ta, "வணக்கம் நண்பா"),
        (SpokenLanguage::Te, "నమస్కారం మిత్రమా"),
        (SpokenLanguage::Ml, "നമസ്കാരം സുഹൃത്തേ"),
        (SpokenLanguage::Mr, "मी उद्या येतो आहे"),
        (SpokenLanguage::Gu, "કેમ છો મિત્ર"),
        (SpokenLanguage::Pa, "ਸਤ ਸ੍ਰੀ ਅਕਾਲ"),
        (SpokenLanguage::Ur, "آپ کیسے ہیں؟"),
        (SpokenLanguage::Ne, "तपाईंलाई कस्तो छ"),
        (SpokenLanguage::De, "Schöne Grüße aus München"),
        (SpokenLanguage::It, "Perché no? È così"),
        (SpokenLanguage::Pt, "Não, amanhã às 10"),
        (SpokenLanguage::Ja, "明日は会議です。"),
        (SpokenLanguage::Ko, "내일 회의가 있습니다"),
        (SpokenLanguage::Zh, "明天有会议。"),
        (SpokenLanguage::Ar, "مرحبا يا صديقي"),
        (SpokenLanguage::Ru, "Завтра встреча"),
    ];

    #[test]
    fn native_only_languages_render_unchanged_even_with_romanized_modes_on() {
        for (language, text) in NATIVE_ONLY_SAMPLES {
            for script in [ScriptPreference::Native, ScriptPreference::Romanized] {
                let explicit = render(text, language, script, script);
                let mut auto_input = RenderInput::new(text, prefs(SpokenLanguage::Auto, script, script));
                auto_input.metadata.detected_language = Some(language.code().into());
                // Auto may be mislabelled Hindi, so Hinglish still applies to these two there.
                let auto = (!language.is_non_hindi_devanagari() || script == ScriptPreference::Native)
                    .then(|| render_transcript(&auto_input));
                for result in [Some(explicit), auto].into_iter().flatten() {
                    assert_eq!(result.rendered, text, "{language:?} {script:?}");
                    assert_eq!(result.status, RenderStatus::Rendered, "{language:?} {:?}", result.warnings);
                    assert!(result.automatic_insert_allowed);
                }
            }
        }
    }

    #[test]
    fn auto_hinglish_survives_hindi_mislabelled_as_marathi_or_nepali() {
        for label in ["mr", "ne"] {
            let mut input = RenderInput::new(
                "भाई कल meeting है",
                prefs(SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Native),
            );
            input.metadata.detected_language = Some(label.into());
            let mut got = render_transcript(&input);
            assert_eq!(got.rendered, "bhai kal meeting hai", "{label}");
            got.add_review_warnings(speech_quality_warnings(
                &got.original,
                SpokenLanguage::Auto,
                Some(label),
                SpeechPath::Transcribed { large_model: false },
            ));
            assert_eq!(got.status, RenderStatus::NeedsReview);
            assert!(!got.automatic_insert_allowed);
        }
    }

    #[test]
    fn glossary_terms_do_not_match_inside_longer_words() {
        for (term, text) in [("सत", "सत्य"), ("राज", "राज\u{093C}"), ("ಅವನ", "ಅವನ್ನು"), ("cafe", "cafe\u{0301}")] {
            let mut input = RenderInput::new(
                text,
                prefs(SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Romanized),
            );
            input.glossary_terms = vec![term.into()];
            let got = render_transcript(&input);
            assert_eq!(got.status, RenderStatus::Rendered, "{term} in {text}: {:?}", got.errors);
            assert!(got.mappings.iter().all(|m| m.kind != MappingKind::Protected), "{term} in {text}");
        }
    }

    #[test]
    fn garbled_recognizer_output_is_caught_without_flagging_real_speech() {
        // Real Whisper Small output for clear Kannada, Bengali and Telugu clips.
        for text in [
            ", , , , , , , , , , ,",
            "ಇರ್ರ್ಯಾರ್ಯಾರ್ಯಾರ್ಯಾರ್ಯಾರ್ಯಾರ್ಯಾರ್ಯಾರ್ಯಾರ್ಯಾ",
            "ಇರಿರಿರಿರಿರಿರಿರಿರಿರಿರಿರಿರಿರಿರಿರಿ",
            "ḍ ḍ ḍ ḍ ḍ ḍ ḍ ḍ ḍ",
        ] {
            assert!(is_garbled_transcript(text), "{text}");
        }
        for text in [
            "",
            "10",
            "1000000000000",
            "no no no no",
            "bye bye",
            "very very very good",
            "The meeting is tomorrow at ten in the morning.",
            "ನನ್ನ ಸಹೋದರ ನದಿಯ ಹತ್ತಿರ ಒಂದು ಸಣ್ಣ ಮನೆಯಲ್ಲಿ ವಾಸಿಸುತ್ತಾನೆ.",
            "会議は明日の午前十時です。",
        ] {
            assert!(!is_garbled_transcript(text), "{text}");
        }
    }

    #[test]
    fn unreliable_languages_need_review_and_tested_ones_do_not() {
        use SpeechPath::*;
        let warned = |spoken, detected, path| {
            speech_quality_warnings("words", spoken, detected, path)
                .iter()
                .any(|w| w.code == RenderWarningCode::ExperimentalLanguage)
        };
        let small = Transcribed { large_model: false };
        let large = Transcribed { large_model: true };
        let small_english = WhisperTranslated { large_model: false };
        let large_english = WhisperTranslated { large_model: true };
        assert!(warned(SpokenLanguage::Kn, None, small));
        assert!(warned(SpokenLanguage::Kn, None, small_english));
        assert!(warned(SpokenLanguage::Kn, None, large_english));
        assert!(warned(SpokenLanguage::Auto, Some("bn"), small));
        // The large model fixes Kannada text. Bengali and Telugu still slip with it.
        assert!(!warned(SpokenLanguage::Kn, None, large));
        assert!(!warned(SpokenLanguage::Auto, Some("kn"), large));
        for language in [SpokenLanguage::Bn, SpokenLanguage::Te, SpokenLanguage::Ml] {
            assert!(warned(language, None, large), "{language:?}");
        }
        // Tamil transcribes well, but Whisper's English translation invented meaning in testing.
        assert!(!warned(SpokenLanguage::Ta, None, small));
        assert!(warned(SpokenLanguage::Ta, None, small_english));
        // The small model turned a Hindi fever into hunger; the large one did not.
        assert!(warned(SpokenLanguage::Hi, None, small_english));
        assert!(!warned(SpokenLanguage::Hi, None, large_english));
        assert!(!warned(SpokenLanguage::Hi, None, small));
        // Text translated by the local model is always read first, even when Auto found nothing.
        for language in [SpokenLanguage::Kn, SpokenLanguage::Ta, SpokenLanguage::Hi, SpokenLanguage::Auto] {
            assert!(warned(language, None, TextTranslated), "{language:?}");
        }
        for language in [SpokenLanguage::En, SpokenLanguage::Es, SpokenLanguage::Ja] {
            for path in [small, large, small_english, large_english] {
                assert!(!warned(language, None, path));
            }
        }
        assert!(!warned(SpokenLanguage::Auto, None, small));
    }

    #[test]
    fn native_only_languages_route_wrong_script_output_to_review() {
        for (language, _) in NATIVE_ONLY_SAMPLES {
            let latin_language = language.native_scripts().contains(&WritingScript::Latin);
            let latin = render("hello there", language, ScriptPreference::Native, ScriptPreference::Native);
            assert_eq!(latin.rendered, "hello there");
            assert_eq!(latin.automatic_insert_allowed, latin_language, "{language:?}");

            let kannada = render("ನಮಸ್ಕಾರ", language, ScriptPreference::Native, ScriptPreference::Native);
            assert_eq!(kannada.rendered, "ನಮಸ್ಕಾರ");
            assert_eq!(kannada.status, RenderStatus::NeedsReview, "{language:?}");
            assert!(kannada
                .warnings
                .iter()
                .any(|w| w.code == RenderWarningCode::AmbiguousScriptMismatch && w.message.contains("Kannada")));
        }
        // Punjabi answered in Devanagari or Arabic script must not auto-insert.
        for text in ["सत श्री अकाल", "ست سری اکال"] {
            let got = render(text, SpokenLanguage::Pa, ScriptPreference::Native, ScriptPreference::Native);
            assert_eq!(got.status, RenderStatus::NeedsReview);
            assert_eq!(got.rendered, text);
        }
    }

    #[test]
    fn joiners_in_other_scripts_do_not_trigger_romanized_rendering() {
        for text in ["می\u{200C}خواہم", "അവന്\u{200D}"] {
            let got = render(text, SpokenLanguage::Auto, ScriptPreference::Romanized, ScriptPreference::Romanized);
            assert_eq!(got.status, RenderStatus::Rendered, "{:?}", got.errors);
            assert_eq!(got.rendered, text);
        }
    }

    #[test]
    fn app_override_is_applied_via_resolved_preferences_not_by_renderer() {
        let global = GlobalPreferences::new(
            SpokenLanguage::Auto,
            ScriptPreference::Native,
            ScriptPreference::Native,
        );
        let mut overrides: AppOverrideMap = AppOverrideMap::new();
        overrides.insert(
            "com.apple.Notes".into(),
            AppOverride {
                app_id: "com.apple.Notes".into(),
                app_name: Some("Notes".into()),
                values: PreferenceOverride {
                    spoken_language: None,
                    hi_script: Some(ScriptPreference::Romanized),
                    kn_script: None,
                    output_mode: None,
                },
            },
        );
        let resolved = crate::prefs::resolve_preferences(&global, &overrides, Some("com.apple.Notes"));
        let result = render_transcript(&RenderInput::new("भाई कल meeting है।", resolved));
        assert_eq!(result.rendered, "bhai kal meeting hai।");
        // Global resolution is unaffected for other apps.
        let other = crate::prefs::resolve_preferences(&global, &overrides, Some("com.example.Other"));
        let untouched = render_transcript(&RenderInput::new("भाई कल meeting है।", other));
        assert_eq!(untouched.rendered, "भाई कल meeting है।");
    }

    #[test]
    fn empty_text_and_punctuation_only_are_safe() {
        for text in ["", "   ", "?!...", "12345", "🙂"] {
            let result = render(
                text,
                SpokenLanguage::Auto,
                ScriptPreference::Romanized,
                ScriptPreference::Romanized,
            );
            assert_eq!(result.rendered, text);
            assert_eq!(result.status, RenderStatus::Rendered);
            assert!(result.errors.is_empty());
        }
    }

    #[test]
    fn danda_punctuation_is_preserved_not_changed() {
        let result = render(
            "भेज देना।",
            SpokenLanguage::Auto,
            ScriptPreference::Romanized,
            ScriptPreference::Native,
        );
        assert_eq!(result.rendered, "bhej dena।");
        assert_eq!(result.status, RenderStatus::Rendered);
    }

    #[test]
    fn protected_kind_for_number_span_is_present_in_mappings() {
        let spans = find_protected_spans("at 10:30.", &[], &[]);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].kind, ProtectedKind::Number);
        assert_eq!(spans[0].text("at 10:30."), "10:30");
    }
}
