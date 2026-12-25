//! Deterministic, offline native-to-Latin transliteration for Devanagari and Kannada.
//!
//! The engine is an abugida (akshara) transliterator with conversational, language-specific
//! spelling rules plus a versioned word lexicon. It never translates and never produces
//! scholarly diacritics. Unknown words fall back to the rule engine; unsupported characters
//! fail the conversion so the caller can retain the original and ask for review.

use std::collections::HashMap;
use std::sync::LazyLock;

const HI_LEXICON_TSV: &str = include_str!("../data/hi_lexicon.tsv");
const KN_LEXICON_TSV: &str = include_str!("../data/kn_lexicon.tsv");

pub const HI_LEXICON_VERSION: &str = "hi-lexicon-2026.12.1";
pub const KN_LEXICON_VERSION: &str = "kn-lexicon-2026.12.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndicScript {
    Devanagari,
    Kannada,
}

impl IndicScript {
    pub fn name(self) -> &'static str {
        match self {
            IndicScript::Devanagari => "devanagari",
            IndicScript::Kannada => "kannada",
        }
    }

    pub fn lexicon_version(self) -> &'static str {
        match self {
            IndicScript::Devanagari => HI_LEXICON_VERSION,
            IndicScript::Kannada => KN_LEXICON_VERSION,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslitError {
    /// A character inside the run is not part of the supported script model.
    UnsupportedChar(char),
    /// The run contained no transliterable letters.
    Empty,
}

impl std::fmt::Display for TranslitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TranslitError::UnsupportedChar(c) => {
                write!(f, "unsupported character U+{:04X} in native-script run", *c as u32)
            }
            TranslitError::Empty => write!(f, "native-script run contains no letters"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transliteration {
    pub output: String,
    pub from_lexicon: bool,
}

static HI_LEXICON: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| parse_lexicon(HI_LEXICON_TSV));
static KN_LEXICON: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| parse_lexicon(KN_LEXICON_TSV));

fn parse_lexicon(tsv: &'static str) -> HashMap<&'static str, &'static str> {
    let mut map = HashMap::new();
    for line in tsv.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split('\t');
        if let (Some(native), Some(roman)) = (parts.next(), parts.next()) {
            let native = native.trim();
            let roman = roman.trim();
            if !native.is_empty() && !roman.is_empty() {
                map.insert(native, roman);
            }
        }
    }
    map
}

pub fn lexicon_len(script: IndicScript) -> usize {
    match script {
        IndicScript::Devanagari => HI_LEXICON.len(),
        IndicScript::Kannada => KN_LEXICON.len(),
    }
}

/// Strip zero-width joiners used for ligature control and settle on one spelling for letters
/// Unicode can encode two ways, so equivalent input always gives the same output.
fn canonical_word(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        // Precomposed nukta letters become base + nukta, the form the lexicon uses.
        let base = match c {
            '\u{200C}' | '\u{200D}' => continue,
            '\u{0958}' => 'क',
            '\u{0959}' => 'ख',
            '\u{095A}' => 'ग',
            '\u{095B}' => 'ज',
            '\u{095C}' => 'ड',
            '\u{095D}' => 'ढ',
            '\u{095E}' => 'फ',
            '\u{095F}' => 'य',
            // Split Kannada vowel signs become the single sign.
            '\u{0CD5}' | '\u{0CD6}' | '\u{0CC2}' => {
                let joined = match (out.chars().next_back(), c) {
                    (Some('\u{0CBF}'), '\u{0CD5}') => Some('\u{0CC0}'),
                    (Some('\u{0CC6}'), '\u{0CD5}') => Some('\u{0CC7}'),
                    (Some('\u{0CC6}'), '\u{0CD6}') => Some('\u{0CC8}'),
                    (Some('\u{0CC6}'), '\u{0CC2}') => Some('\u{0CCA}'),
                    (Some('\u{0CCA}'), '\u{0CD5}') => Some('\u{0CCB}'),
                    _ => None,
                };
                if joined.is_some() {
                    out.pop();
                }
                out.push(joined.unwrap_or(c));
                continue;
            }
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push(base);
        out.push('\u{093C}');
    }
    out
}

/// Transliterate one native-script word. The caller must pass a single word made only of
/// that script's letters, marks and joiners; punctuation is handled by the renderer.
pub fn transliterate_word(word: &str, script: IndicScript) -> Result<Transliteration, TranslitError> {
    let clean = canonical_word(word);
    if clean.is_empty() {
        return Err(TranslitError::Empty);
    }
    let lexicon = match script {
        IndicScript::Devanagari => &*HI_LEXICON,
        IndicScript::Kannada => &*KN_LEXICON,
    };
    if let Some(known) = lexicon.get(clean.as_str()) {
        return Ok(Transliteration {
            output: (*known).to_string(),
            from_lexicon: true,
        });
    }
    let units = parse_units(&clean, script)?;
    if units.is_empty() {
        return Err(TranslitError::Empty);
    }
    Ok(Transliteration {
        output: render_units(&units, script),
        from_lexicon: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tail {
    None,
    Anusvara,
    Candrabindu,
    Visarga,
}

#[derive(Debug, Clone)]
struct Unit {
    onset: String,
    /// Roman vowel for this akshara (`"a"` for inherent, matra value, independent vowel value,
    /// or `None` when a virama suppresses the vowel).
    vowel: Option<&'static str>,
    independent_vowel: bool,
    has_inherent: bool,
    /// Number of consonants in the onset cluster (1 = simple consonant).
    consonants: u8,
    tail: Tail,
}

impl Unit {
    fn starts_with_consonant(&self) -> bool {
        !self.independent_vowel && self.consonants > 0
    }
}

fn render_units(units: &[Unit], script: IndicScript) -> String {
    let mut out = String::new();
    let last = units.len().saturating_sub(1);
    for (i, unit) in units.iter().enumerate() {
        let mut vowel: Option<&'static str> = unit.vowel;
        // A nasal or visarga mark keeps the inherent vowel sounded: स्वयं, नमः, पसंदी.
        if script == IndicScript::Devanagari && unit.has_inherent && unit.tail == Tail::None {
            let mut drop = false;
            if i == last {
                // Word-final inherent schwa is not pronounced in conversational Hindi.
                drop = true;
            } else if i > 0 {
                let next = &units[i + 1];
                if next.starts_with_consonant() && next.consonants == 1 && next.has_explicit_matra() {
                    drop = true;
                }
            }
            if drop {
                vowel = None;
            }
        }
        out.push_str(&unit.onset);
        if let Some(v) = vowel {
            out.push_str(v);
        }
        if unit.tail != Tail::None {
            out.push_str(tail_text(
                unit.tail,
                units.get(i + 1),
                script == IndicScript::Devanagari && unit.has_inherent,
            ));
        }
    }
    out
}

impl Unit {
    fn has_explicit_matra(&self) -> bool {
        !self.has_inherent && !self.independent_vowel && self.vowel.is_some()
    }
}

fn tail_text(tail: Tail, next: Option<&Unit>, after_inherent: bool) -> &'static str {
    match tail {
        Tail::None => "",
        Tail::Visarga => "h",
        Tail::Anusvara => {
            // Anusvara assimilates to a following labial stop/nasal. After a word-final inherent
            // vowel it is an "m" (एवं, स्वयं); after a vowel sign it is a nasal "n" (में, नहीं).
            if next.is_none() && after_inherent {
                return "m";
            }
            match next.and_then(|n| n.onset.chars().next()) {
                Some('p') | Some('b') | Some('m') => "m",
                _ => "n",
            }
        }
        Tail::Candrabindu => "n",
    }
}

fn parse_units(chars: &str, script: IndicScript) -> Result<Vec<Unit>, TranslitError> {
    let chars: Vec<char> = chars.chars().collect();
    let mut units = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\u{200C}' || c == '\u{200D}' {
            i += 1;
            continue;
        }
        if let Some(unit) = parse_consonant_unit(&chars, &mut i, script)? {
            units.push(unit);
            continue;
        }
        if let Some((roman, _)) = independent_vowel(c, script) {
            i += 1;
            let mut unit = Unit {
                onset: String::new(),
                vowel: Some(roman),
                independent_vowel: true,
                has_inherent: false,
                consonants: 0,
                tail: Tail::None,
            };
            consume_tails(&chars, &mut i, script, &mut unit);
            units.push(unit);
            continue;
        }
        // Stray combining marks or unknown characters cannot be converted faithfully.
        return Err(TranslitError::UnsupportedChar(c));
    }
    Ok(units)
}

fn consume_tails(chars: &[char], i: &mut usize, script: IndicScript, unit: &mut Unit) {
    while *i < chars.len() {
        let c = chars[*i];
        let tail = match script {
            IndicScript::Devanagari => match c {
                '\u{0902}' => Some(Tail::Anusvara),
                '\u{0901}' => Some(Tail::Candrabindu),
                '\u{0903}' => Some(Tail::Visarga),
                _ => None,
            },
            IndicScript::Kannada => match c {
                '\u{0C82}' => Some(Tail::Anusvara),
                '\u{0C81}' => Some(Tail::Candrabindu),
                '\u{0C83}' => Some(Tail::Visarga),
                _ => None,
            },
        };
        match tail {
            Some(t) => {
                // Prefer anusvara if two marks are stacked (malformed input still converts).
                if unit.tail == Tail::None || t == Tail::Anusvara {
                    unit.tail = t;
                }
                *i += 1;
            }
            None => break,
        }
    }
}

fn script_constants(script: IndicScript) -> (char, char, bool) {
    match script {
        IndicScript::Devanagari => ('\u{094D}', '\u{093C}', true),
        IndicScript::Kannada => ('\u{0CCD}', '\u{0CBC}', false),
    }
}

/// Parse a consonant akshara starting at `*i` (possibly with nukta and conjuncts).
/// Returns Ok(None) when the next character is not a consonant (index untouched).
fn parse_consonant_unit(
    chars: &[char],
    i: &mut usize,
    script: IndicScript,
) -> Result<Option<Unit>, TranslitError> {
    let (virama, nukta, _) = script_constants(script);
    let Some((first, next_i)) = consonant_at(chars, *i, script) else {
        return Ok(None);
    };
    let mut onset = first.to_string();
    let mut idx = next_i;
    let mut consonants = 1u8;

    // Consume conjuncts: virama followed by another consonant (joiners allowed in between).
    loop {
        if idx < chars.len() && chars[idx] == virama {
            let mut look = idx + 1;
            while look < chars.len() && (chars[look] == '\u{200C}' || chars[look] == '\u{200D}') {
                look += 1;
            }
            if let Some((next_onset, after)) = consonant_at(chars, look, script) {
                onset.push_str(next_onset);
                consonants = consonants.saturating_add(1);
                idx = after;
                continue;
            }
            // Trailing virama (dead consonant / half form): no vowel.
            idx += 1;
            let mut unit = Unit {
                onset,
                vowel: None,
                independent_vowel: false,
                has_inherent: false,
                consonants,
                tail: Tail::None,
            };
            consume_tails(chars, &mut idx, script, &mut unit);
            *i = idx;
            return Ok(Some(unit));
        }
        if let Some((vowel, after)) = matra_at(chars, idx, script) {
            idx = after;
            let mut unit = Unit {
                onset,
                vowel: Some(vowel),
                independent_vowel: false,
                has_inherent: false,
                consonants,
                tail: Tail::None,
            };
            consume_tails(chars, &mut idx, script, &mut unit);
            *i = idx;
            return Ok(Some(unit));
        }
        break;
    }

    // No matra and no virama: inherent vowel.
    let mut unit = Unit {
        onset,
        vowel: Some("a"),
        independent_vowel: false,
        has_inherent: true,
        consonants,
        tail: Tail::None,
    };
    consume_tails(chars, &mut idx, script, &mut unit);
    let _ = nukta;
    *i = idx;
    Ok(Some(unit))
}

/// Returns the onset romanization for a consonant at `idx`, consuming an optional nukta.
fn consonant_at(chars: &[char], idx: usize, script: IndicScript) -> Option<(&'static str, usize)> {
    let c = *chars.get(idx)?;
    let base = consonant_roman(c, script)?;
    let (nukta, _) = match script {
        IndicScript::Devanagari => ('\u{093C}', ()),
        IndicScript::Kannada => ('\u{0CBC}', ()),
    };
    if chars.get(idx + 1) == Some(&nukta) {
        return Some((apply_nukta(c, base, script), idx + 2));
    }
    Some((base, idx + 1))
}

fn apply_nukta(c: char, base: &'static str, script: IndicScript) -> &'static str {
    match script {
        IndicScript::Devanagari => match c {
            'क' => "q",
            'ख' | 'ग' | 'य' => base,
            'ज' => "z",
            'ड' => "r",
            'ढ' => "rh",
            'फ' => "f",
            _ => base,
        },
        IndicScript::Kannada => match c {
            'ಕ' => "q",
            'ಜ' => "z",
            'ಡ' => "r",
            'ಢ' => "rh",
            'ಫ' => "f",
            'ಯ' | 'ಖ' | 'ಗ' => base,
            _ => base,
        },
    }
}

fn consonant_roman(c: char, script: IndicScript) -> Option<&'static str> {
    match script {
        IndicScript::Devanagari => match c {
            'क' => Some("k"),
            'ख' => Some("kh"),
            'ग' => Some("g"),
            'घ' => Some("gh"),
            'ङ' => Some("ng"),
            'च' => Some("ch"),
            'छ' => Some("chh"),
            'ज' => Some("j"),
            'झ' => Some("jh"),
            'ञ' => Some("ny"),
            'ट' => Some("t"),
            'ठ' => Some("th"),
            'ड' => Some("d"),
            'ढ' => Some("dh"),
            'ण' => Some("n"),
            'त' => Some("t"),
            'थ' => Some("th"),
            'द' => Some("d"),
            'ध' => Some("dh"),
            'न' => Some("n"),
            'प' => Some("p"),
            'फ' => Some("ph"),
            'ब' => Some("b"),
            'भ' => Some("bh"),
            'म' => Some("m"),
            'य' => Some("y"),
            'र' => Some("r"),
            'ऱ' => Some("r"),
            'ल' => Some("l"),
            'ळ' => Some("l"),
            'ऴ' => Some("l"),
            'व' => Some("v"),
            'श' => Some("sh"),
            'ष' => Some("sh"),
            'स' => Some("s"),
            'ह' => Some("h"),
            // Precomposed nukta letters (U+0958..U+095F).
            '\u{0958}' => Some("q"),
            '\u{0959}' => Some("kh"),
            '\u{095A}' => Some("g"),
            '\u{095B}' => Some("z"),
            '\u{095C}' => Some("r"),
            '\u{095D}' => Some("rh"),
            '\u{095E}' => Some("f"),
            '\u{095F}' => Some("y"),
            _ => None,
        },
        IndicScript::Kannada => match c {
            'ಕ' => Some("k"),
            'ಖ' => Some("kh"),
            'ಗ' => Some("g"),
            'ಘ' => Some("gh"),
            'ಙ' => Some("ng"),
            'ಚ' => Some("ch"),
            'ಛ' => Some("chh"),
            'ಜ' => Some("j"),
            'ಝ' => Some("jh"),
            'ಞ' => Some("ny"),
            'ಟ' => Some("t"),
            'ಠ' => Some("th"),
            'ಡ' => Some("d"),
            'ಢ' => Some("dh"),
            'ಣ' => Some("n"),
            'ತ' => Some("t"),
            'ಥ' => Some("th"),
            'ದ' => Some("d"),
            'ಧ' => Some("dh"),
            'ನ' => Some("n"),
            'ಪ' => Some("p"),
            'ಫ' => Some("ph"),
            'ಬ' => Some("b"),
            'ಭ' => Some("bh"),
            'ಮ' => Some("m"),
            'ಯ' => Some("y"),
            'ರ' => Some("r"),
            'ಱ' => Some("r"),
            'ಲ' => Some("l"),
            'ಳ' => Some("l"),
            'ೞ' => Some("l"),
            'ವ' => Some("v"),
            'ಶ' => Some("sh"),
            'ಷ' => Some("sh"),
            'ಸ' => Some("s"),
            'ಹ' => Some("h"),
            _ => None,
        },
    }
}

fn independent_vowel(c: char, script: IndicScript) -> Option<(&'static str, Option<&'static str>)> {
    match script {
        IndicScript::Devanagari => match c {
            'अ' => Some(("a", None)),
            'आ' => Some(("aa", None)),
            'इ' => Some(("i", None)),
            'ई' => Some(("i", None)),
            'उ' => Some(("u", None)),
            'ऊ' => Some(("u", None)),
            'ऋ' => Some(("ri", None)),
            'ऌ' => Some(("li", None)),
            'ए' => Some(("e", None)),
            'ऐ' => Some(("ai", None)),
            'ओ' => Some(("o", None)),
            'औ' => Some(("au", None)),
            'ऑ' => Some(("o", None)),
            'ऍ' | 'ऎ' => Some(("e", None)),
            'ऒ' => Some(("o", None)),
            'ॐ' => Some(("om", None)),
            _ => None,
        },
        IndicScript::Kannada => match c {
            'ಅ' => Some(("a", None)),
            'ಆ' => Some(("aa", None)),
            'ಇ' => Some(("i", None)),
            'ಈ' => Some(("i", None)),
            'ಉ' => Some(("u", None)),
            'ಊ' => Some(("u", None)),
            'ಋ' => Some(("ri", None)),
            'ಌ' => Some(("li", None)),
            'ಎ' => Some(("e", None)),
            'ಏ' => Some(("e", None)),
            'ಐ' => Some(("ai", None)),
            'ಒ' => Some(("o", None)),
            'ಓ' => Some(("o", None)),
            'ಔ' => Some(("au", None)),
            _ => None,
        },
    }
}

/// Returns `(roman_vowel, next_index)` for a dependent vowel sign at `idx`.
fn matra_at(chars: &[char], idx: usize, script: IndicScript) -> Option<(&'static str, usize)> {
    let c = *chars.get(idx)?;
    match script {
        IndicScript::Devanagari => {
            let v = match c {
                // Conversational Hindi writes आ as "a" inside a word; independent आ stays "aa".
                'ा' => "a",
                'ि' | 'ी' => "i",
                'ु' | 'ू' => "u",
                'ृ' | 'ॄ' => "ri",
                'े' | 'ै' => {
                    if c == 'े' {
                        "e"
                    } else {
                        "ai"
                    }
                }
                'ो' | 'ौ' => {
                    if c == 'ो' {
                        "o"
                    } else {
                        "au"
                    }
                }
                'ॉ' | 'ॅ' | 'ॆ' | 'ॊ' => {
                    if c == 'ॉ' || c == 'ॊ' {
                        "o"
                    } else {
                        "e"
                    }
                }
                'ॢ' | 'ॣ' => "li",
                _ => return None,
            };
            Some((v, idx + 1))
        }
        IndicScript::Kannada => {
            let (v, next) = match c {
                'ಾ' => ("aa", idx + 1),
                'ಿ' | 'ೀ' => ("i", idx + 1),
                'ು' | 'ೂ' => ("u", idx + 1),
                'ೃ' | 'ೄ' => ("ri", idx + 1),
                // Two-part vowel signs: ೆ + ಾ = ೊ (o), ೆ + ೕ = ೋ (o), ೆ + ೌ = ೌ (au).
                'ೆ' => match chars.get(idx + 1) {
                    Some('\u{0CC2}') | Some('\u{0CD5}') => ("o", idx + 2),
                    Some('\u{0CCC}') => ("au", idx + 2),
                    _ => ("e", idx + 1),
                },
                'ೇ' => ("e", idx + 1),
                'ೈ' => ("ai", idx + 1),
                'ೊ' | 'ೋ' => ("o", idx + 1),
                'ೌ' => ("au", idx + 1),
                _ => return None,
            };
            Some((v, next))
        }
    }
}

/// Sanity check used by tests and the catalog: a numeral or punctuation is not a word run.
pub fn is_script_word_char(c: char, script: IndicScript) -> bool {
    match script {
        IndicScript::Devanagari => {
            consonant_roman(c, script).is_some()
                || independent_vowel(c, script).is_some()
                || matches!(
                    c as u32,
                    0x0900..=0x0903 | 0x093A..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963
                )
                || c == '\u{200C}'
                || c == '\u{200D}'
        }
        IndicScript::Kannada => {
            consonant_roman(c, script).is_some()
                || independent_vowel(c, script).is_some()
                || matches!(
                    c as u32,
                    0x0C80..=0x0C83 | 0x0CBC..=0x0CCD | 0x0CD5..=0x0CD6 | 0x0CE2..=0x0CE3
                )
                || c == '\u{200C}'
                || c == '\u{200D}'
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(word: &str, script: IndicScript) -> String {
        transliterate_word(word, script).unwrap().output
    }

    #[test]
    fn devanagari_rules_and_conversational_forms() {
        assert_eq!(t("क्या", IndicScript::Devanagari), "kya");
        assert_eq!(t("कर", IndicScript::Devanagari), "kar");
        assert_eq!(t("रहे", IndicScript::Devanagari), "rahe");
        assert_eq!(t("हो", IndicScript::Devanagari), "ho");
        assert_eq!(t("भाई", IndicScript::Devanagari), "bhai");
        assert_eq!(t("कल", IndicScript::Devanagari), "kal");
        assert_eq!(t("करना", IndicScript::Devanagari), "karna");
        assert_eq!(t("नमस्ते", IndicScript::Devanagari), "namaste");
        assert_eq!(t("समझना", IndicScript::Devanagari), "samajhna");
        assert_eq!(t("कमल", IndicScript::Devanagari), "kamal");
        assert_eq!(t("हमारा", IndicScript::Devanagari), "hamara");
        assert_eq!(t("बोलना", IndicScript::Devanagari), "bolna");
        assert_eq!(t("सुनना", IndicScript::Devanagari), "sunna");
        assert_eq!(t("ऑफिस", IndicScript::Devanagari), "office");
        assert_eq!(t("कंबल", IndicScript::Devanagari), "kambal");
    }

    #[test]
    fn kannada_rules() {
        assert_eq!(t("ನಾಳೆ", IndicScript::Kannada), "naale");
        assert_eq!(t("ಇದೆ", IndicScript::Kannada), "ide");
        assert_eq!(t("ಇಲ್ಲ", IndicScript::Kannada), "illa");
        assert_eq!(t("ಮಾಡು", IndicScript::Kannada), "maadu");
        assert_eq!(t("ಕನ್ನಡ", IndicScript::Kannada), "kannada");
        assert_eq!(t("ಗೊತ್ತು", IndicScript::Kannada), "gottu");
        assert_eq!(t("ಬೆಂಗಳೂರು", IndicScript::Kannada), "bengaluru");
        assert_eq!(t("ನಮಸ್ಕಾರ", IndicScript::Kannada), "namaskaara");
        assert_eq!(t("ತುಂಬಾ", IndicScript::Kannada), "tumba");
    }

    #[test]
    fn decomposed_kannada_vowel_signs_are_supported() {
        // ೊ written as ೆ + ಾ
        let decomposed = "ಕ\u{0CC6}\u{0CC2}ಲ";
        assert_eq!(t(decomposed, IndicScript::Kannada), "kola");
    }

    #[test]
    fn kannada_lexicon_typo_fixed_for_imperative_send() {
        let sent = transliterate_word("ಕಳಿಸಿ", IndicScript::Kannada).unwrap();
        assert!(sent.from_lexicon);
        assert_eq!(sent.output, "kalisi");
        // The formal alternative must keep its distinct spelling too.
        assert_eq!(transliterate_word("ಕಳುಹಿಸಿ", IndicScript::Kannada).unwrap().output, "kalhisi");
    }

    #[test]
    fn unknown_native_words_still_convert_and_lexicon_marks_hits() {
        let unknown = transliterate_word("गिरगिट", IndicScript::Devanagari).unwrap();
        assert!(!unknown.from_lexicon);
        assert_eq!(unknown.output, "girgit");
        let known = transliterate_word("क्या", IndicScript::Devanagari).unwrap();
        assert!(known.from_lexicon);
        assert_eq!(known.output, "kya");
    }

    #[test]
    fn final_marks_keep_the_inherent_vowel() {
        for (word, roman) in [
            ("स्वयं", "svayam"),
            ("एवं", "evam"),
            ("नमः", "namah"),
            ("पसंदी", "pasandi"),
            ("ॐ", "om"),
        ] {
            assert_eq!(t(word, IndicScript::Devanagari), roman, "{word}");
        }
    }

    #[test]
    fn equivalent_unicode_spellings_give_the_same_output() {
        for (split, joined) in [
            ("ಬ\u{0CC6}\u{0CD5}ಕು", "ಬೇಕು"),
            ("ಹ\u{0CC6}\u{0CC2}\u{0CD5}ಗು", "ಹೋಗು"),
            ("ಮ\u{0CC6}\u{0CD6}ಸೂರು", "ಮೈಸೂರು"),
            ("ನ\u{0CBF}\u{0CD5}ರು", "ನೀರು"),
        ] {
            assert_eq!(t(split, IndicScript::Kannada), t(joined, IndicScript::Kannada), "{joined}");
        }
        assert_eq!(t("ಬ\u{0CC6}\u{0CD5}ಕು", IndicScript::Kannada), "beku");
        assert_eq!(
            t("\u{095B}रूरी", IndicScript::Devanagari),
            t("ज\u{093C}रूरी", IndicScript::Devanagari)
        );
    }

    #[test]
    fn unsupported_characters_fail_instead_of_guessing() {
        // Devanagari Vedic accent is outside the supported conversational model.
        let err = transliterate_word("क॒", IndicScript::Devanagari).unwrap_err();
        assert_eq!(err, TranslitError::UnsupportedChar('\u{0952}'));
    }

    #[test]
    fn lexicon_files_have_no_duplicate_or_empty_entries() {
        for (tsv, script) in [
            (HI_LEXICON_TSV, IndicScript::Devanagari),
            (KN_LEXICON_TSV, IndicScript::Kannada),
        ] {
            let mut seen = std::collections::HashSet::new();
            for line in tsv.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
                let parts: Vec<&str> = line.split('\t').collect();
                assert_eq!(parts.len(), 2, "line must be native<TAB>roman: {line}");
                assert!(seen.insert(parts[0]), "duplicate lexicon key: {}", parts[0]);
                assert!(
                    parts[1].chars().all(|c| c.is_ascii_lowercase() || c == ' '),
                    "romanization must be plain conversational lower-case Latin: {line}"
                );
                // Every key must be in the script it belongs to.
                assert!(
                    parts[0].chars().all(|c| is_script_word_char(c, script)),
                    "key contains characters outside its script: {line}"
                );
            }
        }
    }
}
