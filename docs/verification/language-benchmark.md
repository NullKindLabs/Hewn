# Language benchmark, 25 December 2026

This is a screening test. It decides which languages the app may paste without a review. It is not a measure of accuracy with real speakers.

## Method

- Model: the shipped `whisper-small-q5_1`, run with the bundled `whisper-cli`.
- Speech: four short everyday sentences per language, spoken by the macOS system voice for that language. No human speech and no background noise.
- **CER** is the character error rate of the transcript. 0 is perfect. Values above 1 mean the model wrote more wrong characters than the sentence contains. Digits written for spoken numbers ("10" for "ten") count as errors.
- **Meaning** is the share of expected English keywords found in the *Translate to English* output. 1 is perfect. It accepts few synonyms, so it understates good translations.

## Shipped model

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
| Hindi | 0.23 | 0.69 | Standard |
| Tamil | 0.10 | 0.31 | Standard for Tamil text, always reviewed for English |
| Telugu | 1.02 | 0.75 | Beta, always reviewed |
| Bengali | 1.02 | 0.25 | Beta, always reviewed |
| Kannada | 2.42 | 0.06 | Beta, always reviewed |

Malayalam, Marathi, Gujarati, Punjabi, Urdu and Nepali have no macOS system voice, so they were not tested. They are Beta and always reviewed.

Kannada does not work with this model. "The meeting is tomorrow at ten in the morning", spoken in Kannada, became "All the people of Nale Valley are dead" in English.

## Larger Whisper models

These are not in the app's catalog. Same sentences, CER / Meaning:

| Language | `medium-q5_0` (539 MB) | `large-v3-q5_0` (1.08 GB) |
| --- | --- | --- |
| Kannada | 0.83 / 0.38 | 0.04 / 0.38 |
| Hindi | 0.19 / 1.00 | 0.07 / 0.94 |
| Tamil | 0.04 / 0.88 | 0.06 / 0.81 |
| Bengali | 1.01 / 0.69 | 0.42 / 0.62 |
| Telugu | 1.06 / 0.88 | 1.04 / 0.94 |
| English | 0.02 / 1.00 | 0.02 / 1.00 |
| Arabic | 0.10 / 0.75 | 0.08 / 0.75 |

`large-v3-q5_0` writes Kannada well, but its direct Kannada to English translation is still weak. It wrote Telugu speech in Kannada script.

## Still to do

Test with real speakers and a real microphone before any language leaves Beta.
