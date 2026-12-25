//! Protected-span detection: URLs, emails, identifiers, numbers, known literal names and
//! glossary terms. Protected spans are never segmented into script runs and are re-validated
//! after rendering.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProtectedKind {
    Url,
    Email,
    Identifier,
    Number,
    KnownName,
    Glossary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedSpan {
    /// UTF-8 byte offsets into the original text.
    pub start: usize,
    pub end: usize,
    pub kind: ProtectedKind,
}

impl ProtectedSpan {
    pub fn text<'a>(&self, text: &'a str) -> &'a str {
        &text[self.start..self.end]
    }
}

static URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b(?:https?://|www\.)[^\s<>"'\x60]+"#).unwrap());
static EMAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b").unwrap()
});
static SNAKE_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b_?[A-Za-z0-9]+(?:_[A-Za-z0-9]+)+\b").unwrap());
static ALNUM_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:[A-Za-z]+[0-9]+[A-Za-z0-9]*|[0-9]+[A-Za-z]+[A-Za-z0-9]*)\b").unwrap());
static VERSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bv?[0-9]+(?:\.[0-9]+){2,}(?:[-+][A-Za-z0-9.\-]+)?\b").unwrap());
static NUMBER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9\p{Nd}]+(?:[.,:/\-][0-9\p{Nd}]+)*%?").unwrap());
static CASHTAG_NUMBER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[₹$€£][0-9\p{Nd}]+(?:[.,][0-9\p{Nd}]+)*").unwrap());

fn push_regex_matches(
    text: &str,
    re: &Regex,
    kind: ProtectedKind,
    out: &mut Vec<ProtectedSpan>,
    trim_url: bool,
) {
    for m in re.find_iter(text) {
        let mut start = m.start();
        let mut end = m.end();
        if trim_url {
            let slice = &text[start..end];
            let mut bytes = slice.len();
            loop {
                let candidate = &slice[..bytes];
                let Some(last) = candidate.chars().last() else {
                    break;
                };
                let trim = match last {
                    '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' => true,
                    ')' => {
                        candidate.matches('(').count() < candidate.matches(')').count()
                    }
                    ']' => candidate.matches('[').count() < candidate.matches(']').count(),
                    '}' => candidate.matches('{').count() < candidate.matches('}').count(),
                    _ => false,
                };
                if !trim {
                    break;
                }
                bytes -= last.len_utf8();
            }
            end = start + bytes;
            if end <= start {
                continue;
            }
        }
        // A match must contain at least one alphanumeric character.
        if !text[start..end].chars().any(|c| c.is_alphanumeric()) {
            start = end;
        }
        if end > start {
            out.push(ProtectedSpan { start, end, kind });
        }
    }
}

fn push_literal_terms(
    text: &str,
    terms: &[String],
    kind: ProtectedKind,
    out: &mut Vec<ProtectedSpan>,
) {
    for term in terms {
        let term = term.trim();
        if term.is_empty() {
            continue;
        }
        let pattern = format!("(?i){}", regex::escape(term));
        let Ok(re) = Regex::new(&pattern) else {
            continue;
        };
        let first_alnum = term.chars().next().is_some_and(|c| c.is_alphanumeric());
        let last_alnum = term.chars().last().is_some_and(|c| c.is_alphanumeric());
        for m in re.find_iter(text) {
            if m.start() >= m.end() {
                continue;
            }
            if first_alnum {
                if let Some(prev) = text[..m.start()].chars().next_back() {
                    if crate::lang::continues_word(prev) {
                        continue;
                    }
                }
            }
            if last_alnum {
                if let Some(next) = text[m.end()..].chars().next() {
                    if crate::lang::continues_word(next) {
                        continue;
                    }
                }
            }
            out.push(ProtectedSpan {
                start: m.start(),
                end: m.end(),
                kind,
            });
        }
    }
}

/// Find all protected spans, merging overlaps while keeping the earliest start.
pub fn find_protected_spans(
    text: &str,
    known_names: &[String],
    glossary_terms: &[String],
) -> Vec<ProtectedSpan> {
    let mut candidates: Vec<ProtectedSpan> = Vec::new();
    push_regex_matches(text, &URL_RE, ProtectedKind::Url, &mut candidates, true);
    push_regex_matches(text, &EMAIL_RE, ProtectedKind::Email, &mut candidates, false);
    push_regex_matches(text, &SNAKE_ID_RE, ProtectedKind::Identifier, &mut candidates, false);
    push_regex_matches(text, &ALNUM_ID_RE, ProtectedKind::Identifier, &mut candidates, false);
    push_regex_matches(text, &VERSION_RE, ProtectedKind::Identifier, &mut candidates, false);
    push_regex_matches(text, &CASHTAG_NUMBER_RE, ProtectedKind::Number, &mut candidates, false);
    push_regex_matches(text, &NUMBER_RE, ProtectedKind::Number, &mut candidates, false);
    push_literal_terms(text, known_names, ProtectedKind::KnownName, &mut candidates);
    push_literal_terms(text, glossary_terms, ProtectedKind::Glossary, &mut candidates);

    candidates.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut merged: Vec<ProtectedSpan> = Vec::new();
    for cand in candidates {
        if let Some(last) = merged.last_mut() {
            if cand.start < last.end {
                if cand.end > last.end {
                    last.end = cand.end;
                }
                continue;
            }
        }
        merged.push(cand);
    }
    merged
}

/// Baseline mapping helper shared by renderer and tests: walk text emitting protected spans
/// and preserved gaps. Used whenever output equals input.
pub fn identity_spans(text: &str, protected: &[ProtectedSpan]) -> Vec<(usize, usize, bool)> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for span in protected {
        if span.start < cursor || span.end > text.len() {
            continue;
        }
        if span.start > cursor {
            out.push((cursor, span.start, false));
        }
        out.push((span.start, span.end, true));
        cursor = span.end;
    }
    if cursor < text.len() {
        out.push((cursor, text.len(), false));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, known: &[&str], glossary: &[&str]) -> Vec<(String, ProtectedKind)> {
        let known: Vec<String> = known.iter().map(|s| s.to_string()).collect();
        let glossary: Vec<String> = glossary.iter().map(|s| s.to_string()).collect();
        find_protected_spans(text, &known, &glossary)
            .into_iter()
            .map(|s| (s.text(text).to_string(), s.kind))
            .collect()
    }

    #[test]
    fn protects_urls_emails_identifiers_and_numbers() {
        let text = "kal send PR_42 to https://example.com/docs?x=1, or mail ops@example.com by 5:30 PM (₹1,200).";
        let got = kinds(text, &[], &[]);
        let values: Vec<&str> = got.iter().map(|(s, _)| s.as_str()).collect();
        assert!(values.contains(&"PR_42"));
        assert!(values.contains(&"https://example.com/docs?x=1"));
        assert!(values.contains(&"ops@example.com"));
        assert!(values.contains(&"5:30"));
        assert!(values.contains(&"₹1,200"));
    }

    #[test]
    fn known_names_and_glossary_terms_are_literal_and_boundary_checked() {
        let got = kinds("Ask Shivaji about kaam and kaamgar today.", &["Shivaji"], &["kaam"]);
        let values: Vec<&str> = got.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(values, vec!["Shivaji", "kaam"]);
        assert_eq!(got[0].1, ProtectedKind::KnownName);
        assert_eq!(got[1].1, ProtectedKind::Glossary);
    }

    #[test]
    fn overlapping_spans_merge_without_duplicates() {
        // Email inside URL query is one URL-ish span, not two overlapping ones.
        let got = kinds("open https://example.com/?email=a@b.co now", &[], &[]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "https://example.com/?email=a@b.co");
    }

    #[test]
    fn versions_and_mixed_identifiers_are_protected() {
        let got = kinds("Release v1.2.3 adds utf8 support for PR42.", &[], &[]);
        let values: Vec<&str> = got.iter().map(|(s, _)| s.as_str()).collect();
        assert!(values.contains(&"v1.2.3"));
        assert!(values.contains(&"utf8"));
        assert!(values.contains(&"PR42"));
    }
}
