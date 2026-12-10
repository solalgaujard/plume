# Speed and accuracy measurements

Measured on 2026-12-04 with `plume-cli bench` on fourteen French dictations of 2 to 12 seconds (synthetic voices,
268 words in all, known text), Apple M4 Pro. "Word errors" counts substitutions, insertions and deletions against
the text that was read; most of the remaining errors of the large model are numbers written as digits.

## Same engine as Plume 1

Plume 1 (the Mac-only Swift app, whisper.cpp 1.9.5) and Plume 2 (Rust, whisper.cpp 1.8.3 through `whisper-rs`)
were run on the same files with the same prompt.

| | Word errors | Identical texts | Average time |
|---|---|---|---|
| Plume 1 (Swift) | 10 / 268 (3.7 %) | reference | 0.63 s |
| Plume 2 (Rust) | 10 / 268 (3.7 %) | 12 of 14, character for character | 0.56 s |

## The fitted window

Whisper encodes a fixed 30-second window whatever the length of the audio; on a slow machine that fixed cost is
most of the wait. Plume can give Whisper a window fitted to the audio instead (never under 15 seconds).

| Large model | Full window | Fitted, 15 s floor | Fitted, 10 s floor |
|---|---|---|---|
| GPU (Metal) | 0.56 s · 10 errors | 0.33 s · 12 errors | not kept |
| CPU, 8 threads | 3.45 s · 9 errors | 1.23 s · 11 errors | 0.89 s · 24 errors |
| CPU, 4 threads | 5.43 s · 9 errors | 1.96 s · 11 errors | not measured |

The 15-second floor costs two words in 268 and cuts the wait by 41 % on a GPU and 64 % on a processor. At ten
seconds the errors more than double: the floor stays at fifteen. Plume turns the fitted window on by itself when
its start-up speed test takes more than a second (`plume-engine/src/transcriber.rs`).

## Which model

Processor alone, four threads:

| Model (setting) | Full window | Fitted window |
|---|---|---|
| large-v3-turbo q5 ("Large") | 5.43 s · 3.4 % errors | 1.96 s · 4.1 % |
| small q5 ("Medium") | 1.43 s · 8.2 % | 0.57 s · 10.1 % |
| base q5 ("Small") | 0.42 s · 21.6 % | 0.18 s · 22.4 % |

The medium model makes twice as many mistakes as the large one, the small one five times as many. This is why
"Automatic" keeps the large model wherever it answers in under 2.5 seconds, and why a GPU build for Windows is
worth having.

## A model left unused

Real dictations on an Apple M4 Pro with 24 GB (large model, GPU, 3 562 chunks over five days), time to transcribe
the first chunk of a dictation by the time since the previous one:

| Since the previous dictation | Dictations | Median | 9 in 10 under |
|---|---|---|---|
| under 1 min | 1 089 | 0.63 s | 0.77 s |
| 1 to 5 min | 283 | 0.67 s | 0.82 s |
| 5 to 30 min | 89 | 0.76 s | 1.08 s |
| 30 min to 2 h | 16 | 0.77 s | 2.85 s |
| over 2 h | 7 | 2.27 s | 4.91 s |

On a MacBook Air M2 with 8 GB and a full swap file, the two dictations of a report took 7.56 s and 5.00 s for ten
seconds of speech (the second one six minutes after the first), against 0.75 s at the start-up test. The memory
of the model was not looked at during a dictation: that it is the cause is the best-supported explanation, not a
proven one.

Since 2.0.2 Plume wakes the model when a dictation starts (`WhisperEngine::wake`): one pass of the encoder and one
step of the decoder, then the voice detector, while the person speaks. Measured on the M4 Pro with
`plume-cli wake`, on a warm model:

| | GPU | Processor alone (fitted window) |
|---|---|---|
| A wake-up | 0.46 s | 2.9 to 3.4 s |
| A 3 s dictation, without a wake-up, then after one | 0.49 s, 0.49 s | 2.5 s, 2.6 to 3.9 s (the machine was in use) |
| The same dictation started 30 ms after a wake-up | 0.91 s, of which 0.42 s waiting | 5.0 s, of which 2.4 s waiting |

The text is the same in the three cases. The dictation waits for the whole wake-up, detector included: on a
Windows machine with four threads, a dictation that ran in Whisper while the detector of the wake-up was still
running took 27 s instead of 2 (two computations of whisper.cpp at once wait for one another). whisper.cpp cannot
be stopped inside the encoder, so a dictation shorter than the wake-up waits for its end: the model is therefore only woken when it has not been used for sixty times
the duration of the start-up test (30 s at least), which keeps a wake-up that was not needed under one part in
sixty of the time. What the wake-up saves on a cold model is not measured yet: the log now writes each wake-up
("whisper woken in … after … unused") and, for each chunk, the time of the detector, of the wait for the model
and of Whisper.

With two spoken languages chosen ("fr+en"), each chunk runs the encoder twice, once to choose the language: 1.03 s
instead of 0.63 s for twelve seconds of speech on the GPU.

## Not measured yet

- Real microphones and real voices on this version (the Mac-only version logged a median wait of 0.70 s over
  2 133 real dictations on the same machine).
- Any Windows machine.
- English and German accuracy.
