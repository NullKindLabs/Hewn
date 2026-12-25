//! Prompt construction, context-cap enforcement and prompt formatting for the optional local
//! rewrite model. No network or model runtime is reachable from this module.

use serde::{Deserialize, Serialize};

use crate::lang::ScriptPreference;
use crate::prefs::ResolvedPreferences;

/// Rewrite context cap including output, per PLAN.md.
pub const REWRITE_CONTEXT_CAP_TOKENS: usize = 2048;
/// Default output budget; reduced dynamically when the transcript is long.
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 384;
/// Provisional local rewrite preview deadline.
pub const REWRITE_DEADLINE_MS: u64 = 8_000;
/// Tokens reserved for chat-template control markers.
const TEMPLATE_OVERHEAD_TOKENS: usize = 24;
/// Minimum output budget below which a rewrite is refused instead of truncated.
const MIN_OUTPUT_TOKENS: u32 = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PromptTemplate {
    ChatMl,
    Llama3,
}

impl PromptTemplate {
    pub fn as_str(self) -> &'static str {
        match self {
            PromptTemplate::ChatMl => "chatml",
            PromptTemplate::Llama3 => "llama3",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "chatml" => Some(PromptTemplate::ChatMl),
            "llama3" => Some(PromptTemplate::Llama3),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewritePrompt {
    pub system: String,
    pub user: String,
    pub max_output_tokens: u32,
    pub estimated_tokens: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RewritePromptError {
    #[error("there is no rendered draft to rewrite")]
    EmptyDraft,
    #[error("the rendered draft is too long for the local rewrite model ({estimated} tokens with output reserve; context cap is {cap})")]
    PromptTooLong { estimated: usize, cap: usize },
}

/// Conservative token estimate without bundling a model-specific tokenizer.
/// ASCII averages roughly 3 characters per token; non-ASCII scripts are counted as one token per
/// character because they usually tokenize less efficiently. This intentionally over-estimates.
pub fn estimate_tokens(text: &str) -> usize {
    let mut ascii_chars = 0usize;
    let mut non_ascii_chars = 0usize;
    let mut whitespace_tokens = 0usize;
    for c in text.chars() {
        if c.is_ascii() {
            ascii_chars += 1;
            if c.is_whitespace() {
                whitespace_tokens += 1;
            }
        } else {
            non_ascii_chars += 1;
        }
    }
    ascii_chars.div_ceil(3) + non_ascii_chars + whitespace_tokens.div_ceil(4)
}

fn system_prompt(preferences: &ResolvedPreferences, protected_terms: &[String]) -> String {
    let mut prompt = String::from(
        "You are Afterquill's local copy editor. Rewrite the user's dictation transcript into clear, natural written text in the same language or language mix.\n\
Rules:\n\
- Do not translate and do not answer questions in the transcript. Rewrite only what was said.\n\
- Preserve every name, number, date, time, URL, email address, code identifier, version, and technical term exactly as written.\n\
- Do not add facts, names, numbers, or commitments that are not in the transcript.\n\
- Output only the rewritten text: no preamble, no explanation, no quotes, and no Markdown fences.\n\
- Keep the transcript's script choices; never introduce characters from another script.\n",
    );
    if preferences.hi_script == ScriptPreference::Romanized
        && !preferences.spoken_language.is_non_hindi_devanagari()
    {
        prompt.push_str("- Hindi is written in Latin script (Hinglish). Never output Devanagari characters.\n");
    }
    if preferences.kn_script == ScriptPreference::Romanized {
        prompt.push_str("- Kannada is written in Latin script (Kanglish). Never output Kannada characters.\n");
    }
    let terms: Vec<&str> = protected_terms
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    if !terms.is_empty() {
        prompt.push_str("- Never change these exact strings: ");
        prompt.push_str(&terms.join("; "));
        prompt.push_str(".\n");
    }
    let _ = preferences;
    prompt
}

/// Build the system/user prompt for the rendered draft, enforcing the 2,048-token cap
/// including reserved output tokens.
pub fn build_rewrite_prompt(
    rendered_draft: &str,
    preferences: &ResolvedPreferences,
    protected_terms: &[String],
) -> Result<RewritePrompt, RewritePromptError> {
    let draft = rendered_draft.trim();
    if draft.is_empty() {
        return Err(RewritePromptError::EmptyDraft);
    }
    let system = system_prompt(preferences, protected_terms);
    let user = draft.to_string();
    let input_tokens = estimate_tokens(&system) + estimate_tokens(&user) + TEMPLATE_OVERHEAD_TOKENS;
    if input_tokens + MIN_OUTPUT_TOKENS as usize > REWRITE_CONTEXT_CAP_TOKENS {
        let estimated = input_tokens + MIN_OUTPUT_TOKENS as usize;
        return Err(RewritePromptError::PromptTooLong {
            estimated,
            cap: REWRITE_CONTEXT_CAP_TOKENS,
        });
    }
    let max_output_tokens = DEFAULT_MAX_OUTPUT_TOKENS
        .min((REWRITE_CONTEXT_CAP_TOKENS - input_tokens) as u32)
        .max(MIN_OUTPUT_TOKENS);
    let estimated_tokens = input_tokens + max_output_tokens as usize;
    Ok(RewritePrompt {
        system,
        user,
        max_output_tokens,
        estimated_tokens,
    })
}

/// Format the prompt for a chat-tuned GGUF and return stop sequences for the worker.
pub fn format_chat_prompt(
    template: PromptTemplate,
    prompt: &RewritePrompt,
) -> (String, Vec<String>) {
    match template {
        PromptTemplate::ChatMl => {
            let text = format!(
                "<|im_start|>system\n{}<|im_end|>\n<|im_start|>user\n{}<|im_end|>\n<|im_start|>assistant\n",
                prompt.system, prompt.user
            );
            (text, vec!["<|im_end|>".into()])
        }
        PromptTemplate::Llama3 => {
            let text = format!(
                "<|begin_of_text|><|start_header_id|>system<|end_header_id|>\n\n{}<|eot_id|><|start_header_id|>user<|end_header_id|>\n\n{}<|eot_id|><|start_header_id|>assistant<|end_header_id|>\n\n",
                prompt.system, prompt.user
            );
            (
                text,
                vec!["<|eot_id|>".into(), "<|end_of_text|>".into()],
            )
        }
    }
}

/// Clean model output treated as inert plain text. Removes special stop markers and trims
/// surrounding whitespace; does not interpret or execute anything.
pub fn clean_rewrite_output(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    // llama-cli occasionally prefixes single-turn completions with a transcript marker.
    if let Some(rest) = text.strip_prefix("> ") {
        text = rest.trim_start().to_string();
    }
    for marker in [
        "<|im_end|>",
        "<|im_start|>",
        "<|eot_id|>",
        "<|end_of_text|>",
        "<|begin_of_text|>",
        "[end of text]",
    ] {
        if let Some(pos) = text.find(marker) {
            text.truncate(pos);
        }
    }
    // Strip a single wrapping code fence if the model ignored the no-Markdown rule.
    let trimmed = text.trim();
    if trimmed.starts_with("```") && trimmed.ends_with("```") && trimmed.len() >= 6 {
        let inner = &trimmed[3..trimmed.len() - 3];
        let inner = inner.strip_prefix("text").unwrap_or(inner);
        text = inner.trim().to_string();
    } else {
        text = trimmed.to_string();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::SpokenLanguage;
    use crate::prefs::GlobalPreferences;

    fn prefs(hi: ScriptPreference, kn: ScriptPreference) -> ResolvedPreferences {
        ResolvedPreferences::global(&GlobalPreferences::new(SpokenLanguage::Auto, hi, kn))
    }

    #[test]
    fn prompt_includes_protected_terms_and_script_rules() {
        let p = build_rewrite_prompt(
            "bhai kal meeting hai at 5 PM with Alex",
            &prefs(ScriptPreference::Romanized, ScriptPreference::Native),
            &["release notes".into(), "Alex".into()],
        )
        .unwrap();
        assert!(p.system.contains("Never output Devanagari"));
        assert!(p.system.contains("release notes; Alex"));
        assert!(!p.system.contains("Kannada characters"));
        assert_eq!(p.user, "bhai kal meeting hai at 5 PM with Alex");

        // Marathi drafts stay in Devanagari, so the Hinglish rule must not apply to them.
        let mut marathi = prefs(ScriptPreference::Romanized, ScriptPreference::Native);
        marathi.spoken_language = SpokenLanguage::Mr;
        let m = build_rewrite_prompt("मी उद्या येतो", &marathi, &[]).unwrap();
        assert!(!m.system.contains("Never output Devanagari"));
        assert!(p.max_output_tokens <= DEFAULT_MAX_OUTPUT_TOKENS);
        assert!(p.estimated_tokens <= REWRITE_CONTEXT_CAP_TOKENS);
    }

    #[test]
    fn empty_draft_is_rejected() {
        let err = build_rewrite_prompt("   ", &prefs(ScriptPreference::Native, ScriptPreference::Native), &[]).unwrap_err();
        assert_eq!(err, RewritePromptError::EmptyDraft);
    }

    #[test]
    fn context_cap_includes_output_tokens() {
        let long = "word ".repeat(2000);
        let err = build_rewrite_prompt(&long, &prefs(ScriptPreference::Native, ScriptPreference::Native), &[]).unwrap_err();
        match err {
            RewritePromptError::PromptTooLong { estimated, cap } => {
                assert!(estimated > cap);
                assert_eq!(cap, 2048);
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn long_but_fitting_draft_reduces_output_budget_within_cap() {
        let medium = "word ".repeat(750); // conservatively estimated near the context cap
        let p = build_rewrite_prompt(&medium, &prefs(ScriptPreference::Romanized, ScriptPreference::Romanized), &[]).unwrap();
        assert!(p.estimated_tokens <= REWRITE_CONTEXT_CAP_TOKENS);
        assert!(p.max_output_tokens >= MIN_OUTPUT_TOKENS);
        assert!(p.max_output_tokens < DEFAULT_MAX_OUTPUT_TOKENS);
        let (prompt, stops) = format_chat_prompt(PromptTemplate::ChatMl, &p);
        assert!(prompt.starts_with("<|im_start|>system\n"));
        assert!(prompt.ends_with("<|im_start|>assistant\n"));
        assert!(stops.contains(&"<|im_end|>".to_string()));
    }

    #[test]
    fn llama3_template_is_supported_for_imported_models() {
        let p = build_rewrite_prompt("hello there", &prefs(ScriptPreference::Native, ScriptPreference::Native), &[]).unwrap();
        let (prompt, stops) = format_chat_prompt(PromptTemplate::Llama3, &p);
        assert!(prompt.starts_with("<|begin_of_text|><|start_header_id|>system"));
        assert!(prompt.contains("<|start_header_id|>assistant<|end_header_id|>"));
        assert!(stops.contains(&"<|eot_id|>".to_string()));
    }

    #[test]
    fn output_cleanup_is_plain_text_only() {
        assert_eq!(clean_rewrite_output("  Hello there.  "), "Hello there.");
        assert_eq!(clean_rewrite_output("Hello<|im_end|>junk"), "Hello");
        assert_eq!(clean_rewrite_output("```text\nHello\n```"), "Hello");
        // Script tags or instructions in model output stay inert text; nothing is interpreted.
        let xss = "<script>alert(1)</script>";
        assert_eq!(clean_rewrite_output(xss), xss);
    }
}
