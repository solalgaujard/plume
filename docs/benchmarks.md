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

## Not measured yet

- Real microphones and real voices on this version (the Mac-only version logged a median wait of 0.70 s over
  2 133 real dictations on the same machine).
- Any Windows machine.
- English and German accuracy.
