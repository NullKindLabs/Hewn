//! Rewrite review: token diff, protected-value change detection, script-violation checks and
//! deterministic assembly of accepted hunks. Rewrites always require an explicit commit.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::lang::{
    is_devanagari_letter, is_devanagari_mark, is_kannada_letter, is_kannada_mark,
    is_other_native_mark, ScriptPreference,
};
use crate::prefs::ResolvedPreferences;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ValueCategory {
    Url,
    Email,
    Identifier,
    DateTime,
    Number,
    Term,
    Name,
}

impl ValueCategory {
    pub fn label(self) -> &'static str {
        match self {
            ValueCategory::Url => "URL",
            ValueCategory::Email => "Email",
            ValueCategory::Identifier => "Identifier",
            ValueCategory::DateTime => "Date or time",
            ValueCategory::Number => "Number",
            ValueCategory::Term => "Protected term",
            ValueCategory::Name => "Name",
        }
    }

    fn priority(self) -> u8 {
        match self {
            ValueCategory::Url => 0,
            ValueCategory::Email => 1,
            ValueCategory::Identifier => 2,
            ValueCategory::DateTime => 3,
            ValueCategory::Number => 4,
            ValueCategory::Term => 5,
            ValueCategory::Name => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueSpan {
    pub category: ValueCategory,
    pub value: String,
    /// UTF-8 byte range in the text it was extracted from.
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProtectedChangeKind {
    Changed,
    Added,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedChange {
    pub category: ValueCategory,
    pub kind: ProtectedChangeKind,
    pub rendered_value: Option<String>,
    pub rewrite_value: Option<String>,
    pub rendered_range: Option<[usize; 2]>,
    pub rewrite_range: Option<[usize; 2]>,
}

impl ProtectedChange {
    pub fn detail(&self) -> String {
        let cat = self.category.label();
        match self.kind {
            ProtectedChangeKind::Changed => format!(
                "{cat} changed: {} \u{2192} {}",
                self.rendered_value.as_deref().unwrap_or(""),
                self.rewrite_value.as_deref().unwrap_or("")
            ),
            ProtectedChangeKind::Added => {
                format!("{cat} added: {}", self.rewrite_value.as_deref().unwrap_or(""))
            }
            ProtectedChangeKind::Dropped => {
                format!("{cat} dropped: {}", self.rendered_value.as_deref().unwrap_or(""))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptViolation {
    pub script: String,
    pub message: String,
    pub rendered_range: Option<[usize; 2]>,
    pub rewrite_range: [usize; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FlagKind {
    Changed,
    Added,
    Dropped,
    ScriptViolation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HunkFlag {
    pub kind: FlagKind,
    pub category: Option<ValueCategory>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub id: usize,
    /// Byte range in the rendered draft replaced (or where an insertion happens) by this hunk.
    pub rendered_start: usize,
    pub rendered_end: usize,
    /// Byte range in the rewrite the hunk corresponds to.
    pub rewrite_start: usize,
    pub rewrite_end: usize,
    pub rendered_text: String,
    pub rewrite_text: String,
    /// Sensitive flags: changed/added/dropped protected values or script violations.
    pub flags: Vec<HunkFlag>,
    /// True when accepting this hunk changes a protected value or violates script preferences.
    pub sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewriteStats {
    pub hunks_total: usize,
    pub sensitive_hunks: usize,
    pub protected_changes: usize,
    pub script_violations: usize,
    pub rendered_values: usize,
    pub rewrite_values: usize,
}

/// Complete, previewable rewrite validation. Insertion always requires explicit commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewriteReview {
    pub rendered: String,
    pub rewrite: String,
    pub hunks: Vec<DiffHunk>,
    pub protected_changes: Vec<ProtectedChange>,
    pub script_violations: Vec<ScriptViolation>,
    /// Always true: a rewrite is never inserted automatically.
    pub requires_explicit_commit: bool,
    pub stats: RewriteStats,
}

static URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b(?:https?://|www\.)[^\s<>"'\x60]+"#).unwrap());
static EMAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b").unwrap()
});
static SNAKE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b_?[A-Za-z0-9]+(?:_[A-Za-z0-9]+)+\b").unwrap());
static ALNUM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:[A-Za-z]+[0-9]+[A-Za-z0-9]*|[0-9]+[A-Za-z]+[A-Za-z0-9]*)\b").unwrap());
static VERSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bv?[0-9]+(?:\.[0-9]+){2,}(?:[-+][A-Za-z0-9.\-]+)?\b").unwrap());
static DATETIME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:[0-9]{1,4}[-/][0-9]{1,2}[-/][0-9]{1,4}|[0-9]{1,2}:[0-9]{2}(?::[0-9]{2})?(?:\s?(?:am|pm))?)\b")
        .unwrap()
});
static NUMBER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[₹$€£]?[0-9]+(?:[.,][0-9]+)*%?").unwrap());
static NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b[A-Z][a-z]{1,}\b|\b[A-Z]{2,}(?:[A-Z0-9]*)\b").unwrap()
});

fn trim_url_end(slice: &str) -> usize {
    let mut bytes = slice.len();
    loop {
        let candidate = &slice[..bytes];
        let Some(last) = candidate.chars().last() else {
            break;
        };
        let trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' => true,
            ')' => candidate.matches('(').count() < candidate.matches(')').count(),
            ']' => candidate.matches('[').count() < candidate.matches(']').count(),
            '}' => candidate.matches('{').count() < candidate.matches('}').count(),
            _ => false,
        };
        if !trim {
            break;
        }
        bytes -= last.len_utf8();
    }
    bytes
}

fn push_matches(
    text: &str,
    re: &Regex,
    category: ValueCategory,
    out: &mut Vec<ValueSpan>,
    trim_url: bool,
) {
    for m in re.find_iter(text) {
        let mut end = m.end();
        if trim_url {
            end = m.start() + trim_url_end(&text[m.start()..m.end()]);
        }
        if end <= m.start() {
            continue;
        }
        let value = &text[m.start()..end];
        out.push(ValueSpan {
            category,
            value: value.to_string(),
            start: m.start(),
            end,
        });
    }
}

fn is_sentence_initial(text: &str, start: usize) -> bool {
    let before = &text[..start];
    match before.chars().rev().find(|c| !c.is_whitespace()) {
        None => true,
        Some(c) => matches!(c, '.' | '?' | '!' | '\n' | '\r'),
    }
}

fn push_name_matches(text: &str, out: &mut Vec<ValueSpan>) {
    for m in NAME_RE.find_iter(text) {
        let value = &text[m.start()..m.end()];
        if matches!(value.to_ascii_uppercase().as_str(), "AM" | "PM") {
            continue;
        }
        if is_sentence_initial(text, m.start()) {
            continue;
        }
        out.push(ValueSpan {
            category: ValueCategory::Name,
            value: value.to_string(),
            start: m.start(),
            end: m.end(),
        });
    }
}

fn push_term_matches(text: &str, terms: &[String], out: &mut Vec<ValueSpan>) {
    for term in terms {
        let term = term.trim();
        if term.is_empty() {
            continue;
        }
        let Ok(re) = Regex::new(&format!("(?i){}", regex::escape(term))) else {
            continue;
        };
        let first_alnum = term.chars().next().is_some_and(|c| c.is_alphanumeric());
        let last_alnum = term.chars().last().is_some_and(|c| c.is_alphanumeric());
        for m in re.find_iter(text) {
            if first_alnum {
                if let Some(prev) = text[..m.start()].chars().next_back() {
                    if prev.is_alphanumeric() {
                        continue;
                    }
                }
            }
            if last_alnum {
                if let Some(next) = text[m.end()..].chars().next() {
                    if next.is_alphanumeric() {
                        continue;
                    }
                }
            }
            out.push(ValueSpan {
                category: ValueCategory::Term,
                value: text[m.start()..m.end()].to_string(),
                start: m.start(),
                end: m.end(),
            });
        }
    }
}

/// Extract protected values with non-overlapping, deterministic spans.
pub fn extract_values(text: &str, protected_terms: &[String]) -> Vec<ValueSpan> {
    let mut all: Vec<ValueSpan> = Vec::new();
    push_matches(text, &URL_RE, ValueCategory::Url, &mut all, true);
    push_matches(text, &EMAIL_RE, ValueCategory::Email, &mut all, false);
    push_matches(text, &SNAKE_RE, ValueCategory::Identifier, &mut all, false);
    push_matches(text, &ALNUM_RE, ValueCategory::Identifier, &mut all, false);
    push_matches(text, &VERSION_RE, ValueCategory::Identifier, &mut all, false);
    push_matches(text, &DATETIME_RE, ValueCategory::DateTime, &mut all, false);
    push_matches(text, &NUMBER_RE, ValueCategory::Number, &mut all, false);
    push_term_matches(text, protected_terms, &mut all);
    push_name_matches(text, &mut all);

    all.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(a.category.priority().cmp(&b.category.priority()))
            .then(b.end.cmp(&a.end))
    });
    let mut selected: Vec<ValueSpan> = Vec::new();
    let mut last_end = 0usize;
    for cand in all {
        if cand.start < last_end {
            continue;
        }
        last_end = cand.end;
        selected.push(cand);
    }
    selected
}

fn touches(vs: usize, ve: usize, hs: usize, he: usize) -> bool {
    if hs == he {
        vs <= hs && hs <= ve
    } else {
        vs < he && hs < ve
    }
}

fn compute_protected_changes(
    rendered: &str,
    rewrite: &str,
    rendered_values: &[ValueSpan],
    rewrite_values: &[ValueSpan],
    hunks: &[(usize, usize, usize, usize)],
) -> Vec<ProtectedChange> {
    // Index rewrite values by (category, exact value) so duplicates keep positional order.
    let mut rewrite_buckets: HashMap<(ValueCategory, String), Vec<usize>> = HashMap::new();
    for (i, v) in rewrite_values.iter().enumerate() {
        rewrite_buckets
            .entry((v.category, v.value.clone()))
            .or_default()
            .push(i);
    }
    let mut consumed_rewrite = vec![false; rewrite_values.len()];
    let mut consumed_rendered = vec![false; rendered_values.len()];
    let mut changes = Vec::new();

    // 1. Exact matches cancel out (multiset semantics, preserving duplicates).
    for (ri, rv) in rendered_values.iter().enumerate() {
        if let Some(bucket) = rewrite_buckets.get_mut(&(rv.category, rv.value.clone())) {
            if let Some(wi) = bucket.iter().copied().find(|i| !consumed_rewrite[*i]) {
                consumed_rewrite[wi] = true;
                consumed_rendered[ri] = true;
                let _ = bucket;
            }
        }
    }

    // 2. Replacement hunks: pair unmatched rendered and rewrite values touched by the same
    //    edit, even when the edit changes the value's category (for example 10:30 -> 10.30).
    for &(hr_s, hr_e, hw_s, hw_e) in hunks {
        if hr_s == hr_e || hw_s == hw_e {
            continue;
        }
        let r_indices: Vec<usize> = rendered_values
            .iter()
            .enumerate()
            .filter(|(i, v)| !consumed_rendered[*i] && touches(v.start, v.end, hr_s, hr_e))
            .map(|(i, _)| i)
            .collect();
        let w_indices: Vec<usize> = rewrite_values
            .iter()
            .enumerate()
            .filter(|(i, v)| !consumed_rewrite[*i] && touches(v.start, v.end, hw_s, hw_e))
            .map(|(i, _)| i)
            .collect();
        for (ri, wi) in r_indices.into_iter().zip(w_indices.into_iter()) {
            consumed_rendered[ri] = true;
            consumed_rewrite[wi] = true;
            let rv = &rendered_values[ri];
            let wv = &rewrite_values[wi];
            changes.push(ProtectedChange {
                category: rv.category,
                kind: ProtectedChangeKind::Changed,
                rendered_value: Some(rv.value.clone()),
                rewrite_value: Some(wv.value.clone()),
                rendered_range: Some([rv.start, rv.end]),
                rewrite_range: Some([wv.start, wv.end]),
            });
        }
    }

    // 3. Remaining unmatched rendered values: pair with an unmatched rewrite value of the same
    //    category (Changed), otherwise Dropped.
    for (ri, rv) in rendered_values.iter().enumerate() {
        if consumed_rendered[ri] {
            continue;
        }
        let partner = rewrite_values
            .iter()
            .enumerate()
            .find(|(wi, wv)| !consumed_rewrite[*wi] && wv.category == rv.category);
        if let Some((wi, wv)) = partner {
            consumed_rendered[ri] = true;
            consumed_rewrite[wi] = true;
            changes.push(ProtectedChange {
                category: rv.category,
                kind: ProtectedChangeKind::Changed,
                rendered_value: Some(rv.value.clone()),
                rewrite_value: Some(wv.value.clone()),
                rendered_range: Some([rv.start, rv.end]),
                rewrite_range: Some([wv.start, wv.end]),
            });
        } else {
            consumed_rendered[ri] = true;
            changes.push(ProtectedChange {
                category: rv.category,
                kind: ProtectedChangeKind::Dropped,
                rendered_value: Some(rv.value.clone()),
                rewrite_value: None,
                rendered_range: Some([rv.start, rv.end]),
                rewrite_range: None,
            });
        }
    }

    // 4. Remaining unmatched rewrite values are additions.
    for (wi, wv) in rewrite_values.iter().enumerate() {
        if !consumed_rewrite[wi] {
            changes.push(ProtectedChange {
                category: wv.category,
                kind: ProtectedChangeKind::Added,
                rendered_value: None,
                rewrite_value: Some(wv.value.clone()),
                rendered_range: None,
                rewrite_range: Some([wv.start, wv.end]),
            });
        }
    }

    // Deterministic order: by earliest text position, then category.
    changes.sort_by(|a, b| {
        let ka = a
            .rendered_range
            .map(|r| r[0])
            .or_else(|| a.rewrite_range.map(|r| r[0]))
            .unwrap_or(usize::MAX);
        let kb = b
            .rendered_range
            .map(|r| r[0])
            .or_else(|| b.rewrite_range.map(|r| r[0]))
            .unwrap_or(usize::MAX);
        ka.cmp(&kb)
            .then(a.category.priority().cmp(&b.category.priority()))
            .then(a.kind_label().cmp(b.kind_label()))
    });
    let _ = (rendered, rewrite);
    changes
}

impl ProtectedChange {
    fn kind_label(&self) -> &'static str {
        match self.kind {
            ProtectedChangeKind::Changed => "0-changed",
            ProtectedChangeKind::Added => "1-added",
            ProtectedChangeKind::Dropped => "2-dropped",
        }
    }
}

fn inside_any(ranges: &[(usize, usize)], pos: usize) -> bool {
    ranges.iter().any(|(s, e)| pos >= *s && pos < *e)
}

fn push_script_run_violations(
    rendered: &str,
    rewrite: &str,
    rewrite_values: &[ValueSpan],
    script: &str,
    is_target: fn(char) -> bool,
    message: &str,
    violations: &mut Vec<ScriptViolation>,
) {
    // URLs, emails and explicit protected terms may legitimately contain native script.
    let excluded: Vec<(usize, usize)> = rewrite_values
        .iter()
        .filter(|v| {
            matches!(
                v.category,
                ValueCategory::Url | ValueCategory::Email | ValueCategory::Term
            )
        })
        .map(|v| (v.start, v.end))
        .collect();
    let mut run_start: Option<usize> = None;
    let mut run_end = 0usize;
    let flush = |start: usize, end: usize, violations: &mut Vec<ScriptViolation>| {
        violations.push(ScriptViolation {
            script: script.to_string(),
            message: message.to_string(),
            rendered_range: (!rendered.is_empty()).then_some([0, rendered.len()]),
            rewrite_range: [start, end],
        });
    };
    for (idx, c) in rewrite.char_indices() {
        if is_target(c) && !inside_any(&excluded, idx) {
            if run_start.is_none() {
                run_start = Some(idx);
            }
            run_end = idx + c.len_utf8();
        } else if let Some(start) = run_start.take() {
            flush(start, run_end, violations);
        }
    }
    if let Some(start) = run_start {
        flush(start, run_end, violations);
    }
}

/// Extract native-script words in order, skipping words that sit inside URLs, emails or
/// explicit protected terms. Used to detect partial script drops in native-script drafts.
fn script_words(
    text: &str,
    values: &[ValueSpan],
    is_target: fn(char) -> bool,
) -> Vec<(String, usize, usize)> {
    let excluded: Vec<(usize, usize)> = values
        .iter()
        .filter(|v| {
            matches!(
                v.category,
                ValueCategory::Url | ValueCategory::Email | ValueCategory::Term
            )
        })
        .map(|v| (v.start, v.end))
        .collect();
    let mut words: Vec<(String, usize, usize)> = Vec::new();
    let mut word_start: Option<usize> = None;
    let mut word_end = 0usize;
    let flush = |start: usize, end: usize, words: &mut Vec<(String, usize, usize)>| {
        let word = &text[start..end];
        if word.chars().any(is_target) && !excluded.iter().any(|(s, e)| start < *e && *s < end) {
            words.push((word.to_string(), start, end));
        }
    };
    for (idx, c) in text.char_indices() {
        let is_word_char = c.is_alphanumeric()
            || is_devanagari_mark(c)
            || is_kannada_mark(c)
            || matches!(c, '_' | '\u{200C}' | '\u{200D}');
        if is_word_char {
            if word_start.is_none() {
                word_start = Some(idx);
            }
            word_end = idx + c.len_utf8();
        } else if let Some(start) = word_start.take() {
            flush(start, word_end, &mut words);
        }
    }
    if let Some(start) = word_start {
        flush(start, word_end, &mut words);
    }
    words
}

/// Native-script preference: every native-script word present in the rendered draft (outside
/// protected values) must still appear in the rewrite. This catches partial transliteration or
/// word replacement, not only a complete removal of the script.
fn push_native_script_drop_violations(
    rendered: &str,
    rewrite: &str,
    rendered_values: &[ValueSpan],
    rewrite_values: &[ValueSpan],
    script: &str,
    language: &str,
    is_target: fn(char) -> bool,
    violations: &mut Vec<ScriptViolation>,
) {
    let rendered_words = script_words(rendered, rendered_values, is_target);
    if rendered_words.is_empty() {
        return;
    }
    let mut rewrite_words = script_words(rewrite, rewrite_values, is_target);
    let rewrite_native_count = rewrite_words.len();
    for (word, start, end) in rendered_words {
        if let Some(pos) = rewrite_words.iter().position(|(candidate, _, _)| candidate == &word) {
            rewrite_words.remove(pos);
        } else {
            let message = if rewrite_native_count == 0 {
                format!("{language} script was removed from a native {language} draft.")
            } else {
                format!("Native {language} text was removed or rewritten (partial script drop): \"{word}\".")
            };
            violations.push(ScriptViolation {
                script: script.to_string(),
                message,
                rendered_range: Some([start, end]),
                rewrite_range: [0, rewrite.len()],
            });
        }
    }
}

/// Compute script violations relative to the rendered draft and script preferences.
pub fn check_script_violations(
    rendered: &str,
    rewrite: &str,
    rendered_values: &[ValueSpan],
    rewrite_values: &[ValueSpan],
    preferences: &ResolvedPreferences,
) -> Vec<ScriptViolation> {
    let mut violations = Vec::new();

    // Marathi and Nepali drafts keep Devanagari even when Hinglish is on.
    let non_hindi = preferences.spoken_language.is_non_hindi_devanagari();
    if preferences.hi_script == ScriptPreference::Romanized && !non_hindi {
        push_script_run_violations(
            rendered,
            rewrite,
            rewrite_values,
            "devanagari",
            is_devanagari_letter,
            "Devanagari text appears in a Romanized Hindi draft.",
            &mut violations,
        );
    } else {
        push_native_script_drop_violations(
            rendered,
            rewrite,
            rendered_values,
            rewrite_values,
            "devanagari",
            if non_hindi { preferences.spoken_language.display_name() } else { "Hindi" },
            is_devanagari_letter,
            &mut violations,
        );
    }
    if preferences.kn_script == ScriptPreference::Romanized {
        push_script_run_violations(
            rendered,
            rewrite,
            rewrite_values,
            "kannada",
            is_kannada_letter,
            "Kannada script appears in a Romanized Kannada draft.",
            &mut violations,
        );
    } else {
        push_native_script_drop_violations(
            rendered,
            rewrite,
            rendered_values,
            rewrite_values,
            "kannada",
            "Kannada",
            is_kannada_letter,
            &mut violations,
        );
    }
    violations
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokClass {
    Word,
    Space,
    Punct,
}

#[derive(Debug, Clone)]
struct Token {
    text: String,
    start: usize,
    end: usize,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
        || c == '_'
        || c == '\''
        || c == '\u{2019}'
        || is_devanagari_mark(c)
        || is_kannada_mark(c)
        || is_other_native_mark(c)
        || matches!(c as u32, 0x0300..=0x036F)
}

fn classify(c: char) -> TokClass {
    if c.is_whitespace() {
        TokClass::Space
    } else if is_word_char(c) {
        TokClass::Word
    } else {
        TokClass::Punct
    }
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut current: Option<(TokClass, usize, usize)> = None;
    for (idx, c) in text.char_indices() {
        let class = classify(c);
        let end = idx + c.len_utf8();
        match &mut current {
            Some((cur_class, start, cur_end)) => {
                // Word and whitespace runs group; punctuation is one token per character.
                if *cur_class == class && class != TokClass::Punct {
                    *cur_end = end;
                } else {
                    tokens.push(Token {
                        text: text[*start..*cur_end].to_string(),
                        start: *start,
                        end: *cur_end,
                    });
                    current = Some((class, idx, end));
                }
            }
            None => current = Some((class, idx, end)),
        }
    }
    if let Some((_, start, end)) = current {
        tokens.push(Token {
            text: text[start..end].to_string(),
            start,
            end,
        });
    }
    tokens
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

fn diff_tokens(a: &[Token], b: &[Token]) -> Vec<Op> {
    let n = a.len();
    let m = b.len();
    // Guard against pathological token counts: present as one replacement hunk.
    if (n + 1).saturating_mul(m + 1) > 4_000_000 {
        let mut ops = Vec::with_capacity(n + m);
        for i in 0..n {
            ops.push(Op::Delete(i));
        }
        for j in 0..m {
            ops.push(Op::Insert(j));
        }
        return ops;
    }
    let width = m + 1;
    let mut dp = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * width + j] = if a[i].text == b[j].text {
                dp[(i + 1) * width + (j + 1)] + 1
            } else {
                dp[(i + 1) * width + j].max(dp[i * width + (j + 1)])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i].text == b[j].text {
            ops.push(Op::Equal(i, j));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * width + j] >= dp[i * width + (j + 1)] {
            ops.push(Op::Delete(i));
            i += 1;
        } else {
            ops.push(Op::Insert(j));
            j += 1;
        }
    }
    while i < n {
        ops.push(Op::Delete(i));
        i += 1;
    }
    while j < m {
        ops.push(Op::Insert(j));
        j += 1;
    }
    ops
}

fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
    // Empty ranges (insertions) count as overlapping when they sit inside or at the edge.
    if a.0 == a.1 {
        return b.0 <= a.0 && a.0 <= b.1;
    }
    if b.0 == b.1 {
        return a.0 <= b.0 && b.0 <= a.1;
    }
    a.0 < b.1 && b.0 < a.1
}

fn flag_key(flag: &HunkFlag) -> (FlagKind, Option<ValueCategory>, String) {
    (flag.kind, flag.category, flag.detail.clone())
}

/// Token-diff rendered draft against rewrite, then annotate sensitive hunks.
pub fn validate_rewrite(
    rendered: &str,
    rewrite: &str,
    preferences: &ResolvedPreferences,
    protected_terms: &[String],
) -> RewriteReview {
    let a = tokenize(rendered);
    let b = tokenize(rewrite);
    let ops = diff_tokens(&a, &b);

    let mut hunks: Vec<DiffHunk> = Vec::new();
    let mut idx = 0usize;
    let mut rendered_consumed = 0usize;
    let mut rewrite_consumed = 0usize;
    while idx < ops.len() {
        match ops[idx] {
            Op::Equal(_, _) => {
                rendered_consumed += 1;
                rewrite_consumed += 1;
                idx += 1;
            }
            _ => {
                let start_ops = idx;
                let mut deleted: Vec<usize> = Vec::new();
                let mut inserted: Vec<usize> = Vec::new();
                while idx < ops.len() {
                    match ops[idx] {
                        Op::Equal(_, _) => break,
                        Op::Delete(i) => {
                            deleted.push(i);
                            idx += 1;
                        }
                        Op::Insert(j) => {
                            inserted.push(j);
                            idx += 1;
                        }
                    }
                }
                let _ = start_ops;
                let rendered_start = if let Some(&first) = deleted.first() {
                    a[first].start
                } else if rendered_consumed < a.len() {
                    a[rendered_consumed].start
                } else {
                    rendered.len()
                };
                let rendered_end = if let Some(&last) = deleted.last() {
                    a[last].end
                } else {
                    rendered_start
                };
                let rewrite_start = if let Some(&first) = inserted.first() {
                    b[first].start
                } else if rewrite_consumed < b.len() {
                    b[rewrite_consumed].start
                } else {
                    rewrite.len()
                };
                let rewrite_end = if let Some(&last) = inserted.last() {
                    b[last].end
                } else {
                    rewrite_start
                };
                let rendered_text: String = deleted.iter().map(|i| a[*i].text.as_str()).collect();
                let rewrite_text: String = inserted.iter().map(|j| b[*j].text.as_str()).collect();
                hunks.push(DiffHunk {
                    id: hunks.len(),
                    rendered_start,
                    rendered_end,
                    rewrite_start,
                    rewrite_end,
                    rendered_text,
                    rewrite_text,
                    flags: Vec::new(),
                    sensitive: false,
                });
                rendered_consumed += deleted.len();
                rewrite_consumed += inserted.len();
            }
        }
    }

    // Protected values and script checks are evaluated with the diff hunks available so that
    // edits changing a value's category (10:30 -> 10.30) pair with the right change.
    let hunk_ranges: Vec<(usize, usize, usize, usize)> = hunks
        .iter()
        .map(|h| (h.rendered_start, h.rendered_end, h.rewrite_start, h.rewrite_end))
        .collect();
    let rendered_values = extract_values(rendered, protected_terms);
    let rewrite_values = extract_values(rewrite, protected_terms);
    let protected_changes = compute_protected_changes(
        rendered,
        rewrite,
        &rendered_values,
        &rewrite_values,
        &hunk_ranges,
    );
    let script_violations = check_script_violations(
        rendered,
        rewrite,
        &rendered_values,
        &rewrite_values,
        preferences,
    );

    // Attach protected-value flags to overlapping hunks.
    for change in &protected_changes {
        let flag = HunkFlag {
            kind: match change.kind {
                ProtectedChangeKind::Changed => FlagKind::Changed,
                ProtectedChangeKind::Added => FlagKind::Added,
                ProtectedChangeKind::Dropped => FlagKind::Dropped,
            },
            category: Some(change.category),
            detail: change.detail(),
        };
        let rendered_r = change.rendered_range.map(|r| (r[0], r[1]));
        let rewrite_r = change.rewrite_range.map(|r| (r[0], r[1]));
        for hunk in hunks.iter_mut() {
            let hr = (hunk.rendered_start, hunk.rendered_end);
            let hw = (hunk.rewrite_start, hunk.rewrite_end);
            let hit_rendered = rendered_r.is_some_and(|r| overlaps(hr, r) || overlaps(r, hr) && r.0 == r.1);
            let hit_rewrite = rewrite_r.is_some_and(|r| overlaps(hw, r) || overlaps(r, hw) && r.0 == r.1);
            // Changed pairs should attach once; Added/Dropped only where their own side lives.
            let attach = match change.kind {
                ProtectedChangeKind::Changed => hit_rendered || hit_rewrite,
                ProtectedChangeKind::Dropped => hit_rendered,
                ProtectedChangeKind::Added => hit_rewrite,
            };
            if attach {
                if !hunk.flags.iter().any(|f| flag_key(f) == flag_key(&flag)) {
                    hunk.flags.push(flag.clone());
                }
            }
        }
    }

    // Attach script violations to overlapping rewrite hunks; if none overlap, attach to hunks
    // that removed native-script rendered text, else the first hunk.
    for violation in &script_violations {
        let flag = HunkFlag {
            kind: FlagKind::ScriptViolation,
            category: None,
            detail: violation.message.clone(),
        };
        let vr = (violation.rewrite_range[0], violation.rewrite_range[1]);
        let mut attached = false;
        if vr.0 != vr.1 {
            for hunk in hunks.iter_mut() {
                let hw = (hunk.rewrite_start, hunk.rewrite_end);
                if hw.0 != hw.1 && overlaps(hw, vr) {
                    if !hunk.flags.iter().any(|f| flag_key(f) == flag_key(&flag)) {
                        hunk.flags.push(flag.clone());
                        attached = true;
                    }
                }
            }
        }
        if !attached && !hunks.is_empty() {
            let is_target: fn(char) -> bool = if violation.script == "devanagari" {
                is_devanagari_letter
            } else {
                is_kannada_letter
            };
            let mut attached_any = false;
            for hunk in hunks.iter_mut() {
                if hunk.rendered_text.chars().any(is_target) {
                    if !hunk.flags.iter().any(|f| flag_key(f) == flag_key(&flag)) {
                        hunk.flags.push(flag.clone());
                    }
                    attached_any = true;
                }
            }
            if !attached_any {
                hunks[0].flags.push(flag);
            }
        }
    }

    for hunk in hunks.iter_mut() {
        hunk.sensitive = !hunk.flags.is_empty();
    }

    let stats = RewriteStats {
        hunks_total: hunks.len(),
        sensitive_hunks: hunks.iter().filter(|h| h.sensitive).count(),
        protected_changes: protected_changes.len(),
        script_violations: script_violations.len(),
        rendered_values: rendered_values.len(),
        rewrite_values: rewrite_values.len(),
    };

    RewriteReview {
        rendered: rendered.to_string(),
        rewrite: rewrite.to_string(),
        hunks,
        protected_changes,
        script_violations,
        requires_explicit_commit: true,
        stats,
    }
}

/// Assemble the text that would be inserted for the chosen accepted hunk ids.
/// Accepting every hunk reproduces the rewrite exactly; accepting none reproduces the draft.
pub fn assemble_rewrite(review: &RewriteReview, accepted_hunk_ids: &[usize]) -> String {
    let mut out = String::with_capacity(review.rendered.len().max(review.rewrite.len()));
    let mut cursor = 0usize;
    for hunk in &review.hunks {
        if hunk.rendered_start < cursor || hunk.rendered_start > hunk.rendered_end {
            continue;
        }
        out.push_str(&review.rendered[cursor..hunk.rendered_start]);
        if accepted_hunk_ids.contains(&hunk.id) {
            out.push_str(&hunk.rewrite_text);
        } else {
            out.push_str(&review.rendered[hunk.rendered_start..hunk.rendered_end]);
        }
        cursor = hunk.rendered_end;
    }
    out.push_str(&review.rendered[cursor..]);
    out
}

/// All hunk ids, for "Accept draft".
pub fn all_hunk_ids(review: &RewriteReview) -> Vec<usize> {
    review.hunks.iter().map(|h| h.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::GlobalPreferences;
    use crate::render::{render_transcript, RenderInput};
    use crate::lang::SpokenLanguage;

    fn prefs(hi: ScriptPreference, kn: ScriptPreference) -> ResolvedPreferences {
        ResolvedPreferences::global(&GlobalPreferences::new(SpokenLanguage::Auto, hi, kn))
    }

    #[test]
    fn rewrite_always_requires_explicit_commit_even_when_identical() {
        let r = validate_rewrite("Hello world.", "Hello world.", &prefs(ScriptPreference::Native, ScriptPreference::Native), &[]);
        assert!(r.requires_explicit_commit);
        assert!(r.hunks.is_empty());
        assert!(r.protected_changes.is_empty());
        assert!(r.script_violations.is_empty());
        assert_eq!(assemble_rewrite(&r, &[]), "Hello world.");
    }

    #[test]
    fn detects_changed_numbers_names_urls_identifiers_and_dates() {
        let rendered = "Meet Alex at 10:30 about PR_42 and https://example.com on 2026-12-23.";
        let rewrite = "Meet Ali at 10.30 about PR_43 and https://evil.example on 2026-12-24.";
        let review = validate_rewrite(rendered, rewrite, &prefs(ScriptPreference::Native, ScriptPreference::Native), &[]);
        let changes: Vec<(ValueCategory, ProtectedChangeKind, Option<&str>, Option<&str>)> = review
            .protected_changes
            .iter()
            .map(|c| (c.category, c.kind, c.rendered_value.as_deref(), c.rewrite_value.as_deref()))
            .collect();
        assert!(changes.contains(&(ValueCategory::Name, ProtectedChangeKind::Changed, Some("Alex"), Some("Ali"))), "{changes:?}");
        assert!(changes.contains(&(ValueCategory::DateTime, ProtectedChangeKind::Changed, Some("10:30"), Some("10.30"))), "{changes:?}");
        assert!(changes.contains(&(ValueCategory::Identifier, ProtectedChangeKind::Changed, Some("PR_42"), Some("PR_43"))), "{changes:?}");
        assert!(changes.contains(&(ValueCategory::Url, ProtectedChangeKind::Changed, Some("https://example.com"), Some("https://evil.example"))), "{changes:?}");
        assert!(changes.iter().any(|c| c.0 == ValueCategory::DateTime && c.2 == Some("2026-12-23") && c.3 == Some("2026-12-24")), "{changes:?}");
        assert!(review.hunks.iter().any(|h| h.flags.iter().any(|f| f.category == Some(ValueCategory::Name))), "name hunk flagged");
        assert!(review.hunks.iter().any(|h| h.flags.iter().any(|f| f.category == Some(ValueCategory::DateTime))), "date hunk flagged");
        assert!(review.stats.sensitive_hunks >= 4);
        // Script was untouched; no violations.
        assert!(review.script_violations.is_empty());
    }

    #[test]
    fn flags_dropped_and_added_values_including_duplicates() {
        let rendered = "Send 2 files to Alex and 2 notes to Priya.";
        let rewrite = "Send 3 files to Alex and 2 notes to Priya.";
        let review = validate_rewrite(rendered, rewrite, &prefs(ScriptPreference::Native, ScriptPreference::Native), &[]);
        let kinds: Vec<(ValueCategory, ProtectedChangeKind, Option<&str>, Option<&str>)> = review
            .protected_changes
            .iter()
            .map(|c| (c.category, c.kind, c.rendered_value.as_deref(), c.rewrite_value.as_deref()))
            .collect();
        assert_eq!(kinds.len(), 1, "{kinds:?}");
        assert!(kinds.contains(&(ValueCategory::Number, ProtectedChangeKind::Changed, Some("2"), Some("3"))), "{kinds:?}");
        // The second "2" and all names are preserved: no false flags.
        assert_eq!(review.protected_changes.len(), 1);
        assert!(review.protected_changes.iter().any(|c| c.rendered_value.as_deref() == Some("2") && c.kind == ProtectedChangeKind::Changed));

        // Dropped number without replacement; added URL.
        let dropped = validate_rewrite(
            "There are 3 items left.",
            "There are a few items left.",
            &prefs(ScriptPreference::Native, ScriptPreference::Native),
            &[],
        );
        assert!(dropped.protected_changes.iter().any(|c| c.category == ValueCategory::Number && c.kind == ProtectedChangeKind::Dropped && c.rendered_value.as_deref() == Some("3")));
        let added = validate_rewrite(
            "See the docs.",
            "See the docs at https://example.com/docs.",
            &prefs(ScriptPreference::Native, ScriptPreference::Native),
            &[],
        );
        assert!(added.protected_changes.iter().any(|c| c.category == ValueCategory::Url && c.kind == ProtectedChangeKind::Added));
    }

    #[test]
    fn swapped_identifiers_are_flagged() {
        let rendered = "Move task_A to owner_B and owner_B to task_A.";
        let review = validate_rewrite(
            rendered,
            "Move task_A to owner_B and owner_B to task_A.",
            &prefs(ScriptPreference::Native, ScriptPreference::Native),
            &[],
        );
        assert!(review.protected_changes.is_empty());
        let swapped = validate_rewrite(
            rendered,
            "Move task_B to owner_B and owner_B to task_A.",
            &prefs(ScriptPreference::Native, ScriptPreference::Native),
            &[],
        );
        assert!(swapped.protected_changes.iter().any(|c| c.category == ValueCategory::Identifier && c.rendered_value.as_deref() == Some("task_A")));
        assert!(swapped.protected_changes.iter().any(|c| c.category == ValueCategory::Identifier && c.rewrite_value.as_deref() == Some("task_B") && c.kind == ProtectedChangeKind::Changed));
    }

    #[test]
    fn protected_terms_are_checked_literally() {
        let terms = vec!["release notes".to_string(), "Shivaji".to_string()];
        let review = validate_rewrite(
            "Shivaji will send release notes today.",
            "Shivaji will send the notes today.",
            &prefs(ScriptPreference::Native, ScriptPreference::Native),
            &terms,
        );
        assert!(review.protected_changes.iter().any(|c| c.category == ValueCategory::Term && c.kind == ProtectedChangeKind::Dropped && c.rendered_value.as_deref() == Some("release notes")));
        assert!(review.hunks.iter().any(|h| h.flags.iter().any(|f| f.category == Some(ValueCategory::Term))));
    }

    #[test]
    fn romanized_scripts_still_containing_native_text_are_flagged() {
        let prefs = prefs(ScriptPreference::Romanized, ScriptPreference::Romanized);
        let rendered = "bhai kal meeting hai, naale meeting ide.";
        let review = validate_rewrite(
            rendered,
            "भाई कल meeting है, naale meeting ide.",
            &prefs,
            &[],
        );
        assert!(review.script_violations.iter().any(|v| v.script == "devanagari"));
        assert!(review.hunks.iter().any(|h| h.flags.iter().any(|f| f.kind == FlagKind::ScriptViolation)));
        // A URL containing Devanagari in the rewrite is protected and not counted.
        let protected_url = validate_rewrite(
            rendered,
            "bhai kal meeting hai, see https://example.com/हिंदी and naale meeting ide.",
            &prefs,
            &[],
        );
        assert!(protected_url.script_violations.is_empty(), "{:?}", protected_url.script_violations);
    }

    #[test]
    fn partial_native_script_drop_is_flagged() {
        let prefs = prefs(ScriptPreference::Native, ScriptPreference::Native);
        // One native word kept, one replaced by English: must be flagged as a partial drop.
        let review = validate_rewrite(
            "नमस्ते दोस्त, कल मिलेंगे",
            "नमस्ते friend, kal milenge",
            &prefs,
            &[],
        );
        assert!(review.script_violations.iter().any(|v| v.script == "devanagari" && v.message.contains("दोस्त")), "{:?}", review.script_violations);
        assert!(!review.script_violations.iter().any(|v| v.message.contains("नमस्ते")), "{:?}", review.script_violations);
        assert!(review.hunks.iter().any(|h| h.flags.iter().any(|f| f.kind == FlagKind::ScriptViolation)));

        // Full Kannada drop still flagged; partial Kannada transliteration too.
        let full = validate_rewrite("ನಾಳೆ ಮೀಟಿಂಗ್ ಇದೆ", "Tomorrow there is a meeting", &prefs, &[]);
        assert!(full.script_violations.iter().any(|v| v.script == "kannada" && v.message.contains("removed from a native Kannada draft")));
        let partial = validate_rewrite(
            "ನಾಳೆ meeting ಇದೆ",
            "naale meeting ಇದೆ",
            &prefs,
            &[],
        );
        assert!(partial.script_violations.iter().any(|v| v.script == "kannada" && v.message.contains("ನಾಳೆ")), "{:?}", partial.script_violations);

        // Reordering or punctuation edits that keep every native word are not script drops.
        let reordered = validate_rewrite("नमस्ते दोस्त", "दोस्त, नमस्ते!", &prefs, &[]);
        assert!(reordered.script_violations.is_empty(), "{:?}", reordered.script_violations);

        // Native script inside a protected URL or glossary term is not counted as dropped text.
        let protected = validate_rewrite(
            "देखो https://example.com/हिंदी और शिवाजी",
            "देखो https://example.com/हिंदी और शिवाजी।",
            &prefs,
            &["शिवाजी".to_string()],
        );
        assert!(protected.script_violations.is_empty(), "{:?}", protected.script_violations);
    }

    #[test]
    fn native_script_dropped_by_rewrite_is_flagged() {
        let prefs = prefs(ScriptPreference::Native, ScriptPreference::Native);
        let review = validate_rewrite("नमस्ते दोस्त", "Hello friend", &prefs, &[]);
        assert!(review.script_violations.iter().any(|v| v.script == "devanagari"));
        let fixed = validate_rewrite("नमस्ते दोस्त", "नमस्ते दोस्त!", &prefs, &[]);
        assert!(fixed.script_violations.is_empty());
    }

    #[test]
    fn marathi_drafts_keep_devanagari_with_hinglish_enabled() {
        let mut prefs = prefs(ScriptPreference::Romanized, ScriptPreference::Native);
        prefs.spoken_language = SpokenLanguage::Mr;
        let kept = validate_rewrite("मी उद्या येतो", "मी उद्या येतो.", &prefs, &[]);
        assert!(kept.script_violations.is_empty(), "{:?}", kept.script_violations);
        let dropped = validate_rewrite("मी उद्या येतो", "mi udya yeto", &prefs, &[]);
        assert!(dropped.script_violations.iter().any(|v| v.message.contains("native Marathi draft")));
    }

    #[test]
    fn assembly_accepting_none_all_and_subsets() {
        let rendered = "Meet Alex at 10:30 about PR_42 and the release notes.";
        let rewrite = "Meet Ali at 10:30 about PR_42. The release notes are ready.";
        let review = validate_rewrite(rendered, rewrite, &prefs(ScriptPreference::Native, ScriptPreference::Native), &[]);
        assert!(!review.hunks.is_empty());
        assert_eq!(assemble_rewrite(&review, &[]), rendered);
        assert_eq!(assemble_rewrite(&review, &all_hunk_ids(&review)), rewrite);
        // Accepting one hunk at a time and then all must remain deterministic.
        for h in &review.hunks {
            let partial = assemble_rewrite(&review, &[h.id]);
            assert!(partial.contains(&h.rewrite_text) || h.rewrite_text.is_empty());
            let again = assemble_rewrite(&review, &[h.id]);
            assert_eq!(partial, again);
        }
        // Accept a subset (all but first) and make sure it differs from both endpoints.
        let subset: Vec<usize> = review.hunks.iter().skip(1).map(|h| h.id).collect();
        let partial = assemble_rewrite(&review, &subset);
        assert_ne!(partial, rendered);
        assert_ne!(partial, rewrite);
        // Unknown ids are ignored.
        assert_eq!(assemble_rewrite(&review, &[999]), rendered);
    }

    #[test]
    fn end_to_end_missing_script_fixture_never_claims_auto_insert() {
        let prefs = ResolvedPreferences::global(&GlobalPreferences::new(
            SpokenLanguage::Auto,
            ScriptPreference::Romanized,
            ScriptPreference::Romanized,
        ));
        let mut input = RenderInput::new("भाई कल meeting है", prefs.clone());
        input.pack_versions.hi = None;
        let render = render_transcript(&input);
        assert_eq!(render.status, crate::render::RenderStatus::Failed);
        assert_eq!(render.rendered, render.original);
        // The user can still explicitly copy the original transcript.
        assert!(render.fallback_available);
    }

    #[test]
    fn non_sensitive_edits_have_no_flags() {
        let review = validate_rewrite(
            "please send the file tomorrow",
            "Please send the file tomorrow.",
            &prefs(ScriptPreference::Native, ScriptPreference::Native),
            &[],
        );
        assert!(!review.hunks.is_empty());
        assert!(review.hunks.iter().all(|h| !h.sensitive && h.flags.is_empty()));
        assert!(review.protected_changes.is_empty());
        assert!(review.script_violations.is_empty());
    }
}
