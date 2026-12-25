# Language benchmark, 25 December 2026

This is a screening test. It decides which languages the app may paste without a review. It is not a measure of accuracy with real speakers.

## Method

- Model: `whisper-small-q5_1`, the required model, run with the bundled `whisper-cli`.
- Speech: four short everyday sentences per language, spoken by the macOS system voice for that language. No human speech and no background noise.
- **CER** is the character error rate of the transcript. 0 is perfect. Values above 1 mean the model wrote more wrong characters than the sentence contains. Digits written for spoken numbers ("10" for "ten") count as errors.
- **Meaning** is the share of expected English keywords found in the *Translate to English* output. 1 is perfect. It accepts few synonyms, so it understates good translations.

## Standard model

| Language | CER | Meaning | In the app |
| --- | --- | --- | --- |
| English | 0.02 | 1.00 | Standard |
| Spanish | 0.03 | 0.88 | Standard |
| French | 0.06 | 1.00 | Standard |
| German | 0.03 | 0.94 | Standard |
| Italian | 0.04 | 0.94 | Standard |
| Portuguese | 0.03 | 0.94 | Standard |
| Korean | 0.07 | 0.81 | Standard |
| Russian | 0.07 | 0.69 | Standard |
| Japanese | 0.09 | 0.75 | Standard |
| Arabic | 0.11 | 0.94 | Standard |
| Chinese | 0.18 | 1.00 | Standard |
| Hindi | 0.23 | 0.69 | Standard for Hindi text, always reviewed for English |
| Tamil | 0.10 | 0.31 | Standard for Tamil text, always reviewed for English |
| Telugu | 1.02 | 0.75 | Beta, always reviewed |
| Bengali | 1.02 | 0.25 | Beta, always reviewed |
| Kannada | 2.42 | 0.06 | Beta, always reviewed |

Malayalam, Marathi, Gujarati, Punjabi, Urdu and Nepali have no macOS system voice, so they were not tested. They are Beta and always reviewed.

Kannada does not work with this model. "The meeting is tomorrow at ten in the morning", spoken in Kannada, became "All the people of Nale Valley are dead" in English.

## Larger Whisper models

`large-v3-q5_0` is optional in the app. `medium-q5_0` is not offered. Same sentences, CER / Meaning:

| Language | `medium-q5_0` (539 MB) | `large-v3-q5_0` (1.08 GB) |
| --- | --- | --- |
| Kannada | 0.83 / 0.38 | 0.04 / 0.38 |
| Hindi | 0.19 / 1.00 | 0.07 / 0.94 |
| Tamil | 0.04 / 0.88 | 0.06 / 0.81 |
| Bengali | 1.01 / 0.69 | 0.42 / 0.62 |
| Telugu | 1.06 / 0.88 | 1.04 / 0.94 |
| English | 0.02 / 1.00 | 0.02 / 1.00 |
| Arabic | 0.10 / 0.75 | 0.08 / 0.75 |

`large-v3-q5_0` often writes Telugu speech in Kannada letters. When Telugu is chosen, the app moves the letters back, which lowers the Telugu CER from 1.04 to about 0.19. Telugu stays in Beta.

`large-v3-turbo-q5_0` (574 MB) dropped one whole Kannada sentence and scored worse on Hindi and Bengali, so the app does not offer it.

## Kannada and Hindi with the optional models

An AI assistant (Claude) compared each result with the intended meaning. No native speaker has checked them. A sentence counts only if its full meaning survived, including numbers, days and words like "small" or "before". Voices are still synthetic.

| Path | Full meaning kept |
| --- | --- |
| Kannada speech, Whisper Large, then Gemma 4 E2B | 15 of 24 |
| Correct Kannada text, Gemma 4 E2B | 22 of 24 |
| Hindi speech, standard model translating directly | about 6 of 12 |
| Hindi speech, Whisper Large translating directly | about 10 of 12 |

- Kannada transcripts from Whisper Large had a CER of 0.09 over the 24 sentences. Most lost meaning comes from small spelling slips in the transcript.
- Number words are the clearest translation fault. "Fifteen hundred rupees" became 115 rupees, even from correct Kannada text.
- The standard model turned a Hindi "fever" into "hungry". This is why Hindi to English now opens in Review unless Whisper Large is installed.
- Gemma 4 E4B scored 18 of 24 for Kannada but needs about 7.8 GB of memory instead of 4.6 GB, and takes about twice as long.
- **Gap:** Telugu and Tamil speech through Whisper Large and then Gemma 4 is not measured. The app uses this path when both models are installed. We only have the scores for English made directly by Whisper Large: 0.94 for Telugu and 0.81 for Tamil. So we do not know yet which path is better.
- Typed text translated between 19 language pairs was right for 17. One Malayalam result was a loop, which the app rejects, and one Kannada result contained a broken word.

A short Kannada dictation takes about 2.5 seconds from recording to English on an M4 Pro, and 5 to 7 seconds when the models are not in memory yet.

## Long recordings

Whisper writes at most about 220 tokens for each 30 seconds of audio and drops the rest without a warning. Indic scripts need many tokens for each word, so a dictation could lose words after 15 to 20 seconds. The published alpha.5 has this fault, for example in Hindi.

The app now cuts long recordings in Hindi, Kannada, Bengali, Tamil, Telugu, Malayalam, Marathi, Gujarati, Punjabi and Nepali at quiet points and joins the text. The length of the pieces is still being tuned. This applies when speech is written down, not when Whisper makes English directly.

## Decoding

The warm speech helper used a faster greedy search than `whisper-cli`, so it was less accurate than the tables above. For one Kannada sentence it lost the word "not". It now uses the same beam search. On an M4 Pro this adds about 20 ms with the standard model and 300 ms with Whisper Large for a short sentence.

## Still to do

- Test with real speakers and a real microphone. No other language leaves Beta before that.
- Measure Telugu and Tamil speech through Gemma 4.
- Test the optional models on Windows, on Linux and on a computer with 8 GB of memory.

### The exception: Kannada text

Kannada text already leaves Beta when Whisper Large is installed, so it can be pasted without a review. This is a decision, not a test result with real speakers.

- **Why:** the user reads their own language at the cursor and can see a mistake.
- **What we measured:** a character error rate of 0.09 over 24 synthetic sentences. Small spelling mistakes are common.
- **Weak point:** number words.
- **Not confirmed:** we have not tested it with real speakers.

Kannada to English is different, because the user may not notice a wrong translation. It always opens in Review.
