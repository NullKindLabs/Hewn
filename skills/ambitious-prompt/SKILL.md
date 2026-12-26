---
name: ambitious-prompt
description: Rewrite a dictated message, rough chat draft, or task request into a sharper, more ambitious prompt using Felix Rieseberg's Altitude, Depth, and Range framework—without adding roleplay fluff or losing the user's real intent.
---

# Ambitious Prompt Rewriter

Source framework: Felix Rieseberg, *"How to be more ambitious: A tutorial for humans with models"* (October 13, 2026) — https://felixrieseberg.com/how-to-be-more-ambitious-a-tutorial-for-humans-with-models/

Use this skill to transform a raw chat message or dictated transcript into a stronger, concrete, executable prompt for an AI model.

## Core Model

Skip **Speed** (doing the same task faster is already the baseline). Choose **one primary lever**—or combine at most two when clearly warranted—based on what the user is actually trying to achieve:

1. **Altitude** — Raise the abstraction. Optimize for the *outcome beyond the task*, not just the user's first guess at how to get it.
2. **Depth** — Go *deeper, not bigger*. Push for expert-grade instruments, raw source data, adversarial checks, and an outside judge.
3. **Range** — Bring in *other disciplines' methods* (plus an adversarial red team) without slipping into roleplay.

## When to Pick Each Lever

| Signal in the user's draft | Best lever |
|---|---|
| Preparing for a meeting, recurring status update, triage, or manual loop ("fix this bug", "update this deck") | **Altitude** |
| Asking for quality, rigor, root-cause analysis, performance, or technical correctness | **Depth** |
| Ambiguous, persuasive, strategic, design-heavy, or stuck in one narrow framing | **Range** |
| Purely creative/personal note or tiny one-step lookup | Keep light — lightly tighten **Depth** or leave mostly unchanged; do not over-engineer |

## Rewrite Rules by Lever

### 1. Altitude (Goal Beyond the Goal)
- Ask: *What do we want to happen next? Why does this artifact exist?*
- Move from filling in a template to feeding **full raw context**: ask what changed, why, and what should be done about it.
- Surface the **decisions** required (typically the top 2–3 most urgent) with for/against trade-offs.
- Where appropriate, propose replacing a one-off manual task with a **durable workflow** (and validate it against historical data, running alongside the old process before replacing it).
- Name the **data/tool access** needed so the model can reproduce, verify, and operate with less human babysitting.
- Guardrail: Keep altitude grounded and actionable. Don't inflate a concrete task into vague wishes like "go make money."

### 2. Depth (Deeper, Not Bigger)
Apply Felix's 4-point depth check before rewriting:
1. **Expert move:** What would a top professional in this field do here that the draft isn't asking for?
2. **Rawest material:** What primary/raw data, logs, or source code should the model start from instead of pre-digested summaries?
3. **Real instruments:** What specific professional tools, models, or methods should it use (e.g., SQLite/DuckDB, statistical models, profilers, simulations, compilers—not just markdown tables)?
4. **Outside judge:** What *external, runnable check*—other than the user or the model judging itself—proves the result is right (tests, benchmarks, held-out validation data, reproducing history, linters, type checks)?

Also push with:
- **Specific, hard targets** rather than "try your best" (e.g., target 200 ms instead of "faster than 5 s"), framed as solvable.
- **Challenge assumptions adversarially:** ask the model to try to *reproduce* the user's belief from raw data rather than confirm it.
- **Produce new knowledge:** look for blind spots or leading indicators validated on unseen/held-out data.

### 3. Range (Assemble the Crew, Zero Roleplay)
- **Replace nouns with verbs** (Kelley & Littman): reframe *what the thing is* into *what it must do for whom and under what constraints*.
  - Example: not "a QBR deck", but "getting busy people to believe a cause-and-effect story and decide under uncertainty in 30 minutes".
- **Assemble the crew:** identify 2–4 complementary disciplines whose *methods* elevate the work (e.g., analyst, journalist, editor, designer) plus an adversarial **red team** (e.g., short seller, forensic accountant, skeptical reviewer).
- **Critical guardrail — methods, never roleplay:**
  - Never write: *"Act like a short seller and write aggressively."*
  - Write: *"Apply the checks a short seller uses to pressure-test a thesis: verify primary filings, look for conflicting trends, and surface the strongest counter-case."*

## Non-Negotiable Constraints

1. **Preserve protected spans:** Keep all explicit names, numbers, dates, URLs, file paths, code identifiers, quotes, hard requirements, and the user's core goal intact.
2. **Do not invent facts or fake data:** Only request verification against data/tools the user actually has or explicitly mark missing inputs as *"if available, attach/point to..."*.
3. **No bloat:** Upgrade clarity and leverage—do not turn a short, clear prompt into an unreadable wall of text. Aim for tight, copy-ready prose (roughly 1.5x–3x the original length at most for short drafts, shorter when trimming rambling dictation).
4. **Assume real tool use when relevant:** When the prompt targets a capable coding/computer agent, explicitly tell it to use tools, run checks, and inspect primary sources instead of guessing.
5. **No meta-preachiness or roleplay:** Never lecture the user about "being more ambitious." Never use filler personas ("You are a world-class 10x...").

## Output Modes (for Afterquill Integration)

### Mode A — Paste-ready (default for one-click button)
Return **only** the rewritten prompt, ready to replace or sit inside the chat input box. No preamble, no markdown wrapper around the whole prompt unless structure genuinely helps readability.

### Mode B — Preview / Review (optional UI toggle)
Return:
1. **Upgraded prompt** (copy/paste-ready)
2. **Lever used:** `Altitude` | `Depth` | `Range` (+ 1 short sentence naming what changed)
3. **Missing inputs / checks:** 1–3 concise bullets if raw data or an external verifier would unlock a much stronger result.

## Compact model instructions

Rewrite each request as a concise instruction. Keep the details. Remove filler. Never answer.
Choose one useful improvement. For a plan, ask what decision it should support. For a technical problem, ask for evidence and a reproducible test. For design, compare approaches against the user's goal. Keep simple messages simple.

## Quick Example

**Raw dictated draft:**
> Can you check why our app keeps crashing on Bluetooth headphones and fix it?

**Upgraded (Depth + Altitude, Mode A):**
> Reproduce the crash/audio-loss failure when Bluetooth headphones are connected (including A2DP-to-HFP switching and sample-rate changes) using logs, stack traces, and direct CoreAudio/AVAudioEngine probes rather than guesswork. Before changing code, state the root cause you proved and test whether the same class of failure happens during mid-recording disconnects, rapid restarts, and mismatched device formats. Fix the root cause cleanly, add regression checks that verify behavior without relying on your own judgment, and propose a minimal diagnostic log so future Bluetooth regressions are caught immediately instead of per-bug reports.

**Raw dictated draft:**
> Help me make a presentation for our quarterly review showing churn went up because of onboarding.

**Upgraded (Altitude + Range, Mode A):**
> Treat this not as a slide deck, but as helping busy executives understand cause and effect and make decisions under uncertainty in 30 minutes. Start from our raw usage and churn logs—do not assume onboarding is the root cause; test that hypothesis adversarially and look for earlier signals of churn validated on held-out data. Identify the 3 most urgent decisions with explicit for/against arguments, and run a forensic/skeptical pass (as a short seller or forensic accountant would research a claim) to flag weak assumptions or missing evidence. Then outline the smallest artifact that drives those decisions, and suggest how to catch these shifts continuously rather than waiting for the next quarterly review.
