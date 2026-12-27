# Speed and accuracy

Measured in December 2026 on an Apple M4 Pro with 24 GB, whisper.cpp 1.9.6, unless said otherwise.

## Which model

Read sentences of [FLEURS](https://huggingface.co/datasets/google/fleurs), a public corpus of many speakers. Word errors, after
removing case and punctuation.

| | French, 300 sentences | French, 60 | English, 60 | German, 60 | Time for the 300 |
|---|---|---|---|---|---|
| Whisper large-v3-turbo (q5) | 6.3 % | 6.0 % | 4.3 % | 4.8 % | 261.8 s |
| Parakeet v3 (q4) | 6.1 % | | | | |
| **Parakeet Ultra (q5), the one Plume uses** | **5.5 %** | | | | **45.7 s** |
| Parakeet Ultra (q8) | 5.5 % | 5.0 % | 4.6 % | 3.9 % | |

Parakeet writes what it hears in the language it hears. Whisper guesses a language first, and now and then translates: it was
the reason to change. It stays for the languages Parakeet does not know.

On real dictations by one person, French with English words in it, the two models were compared where they disagreed, by
listening: 1,611 words, some 75 wrong for Whisper and 30 for Parakeet.

## How long it takes

| | |
|---|---|
| Loading the model | 0.26 to 0.9 s, while the person speaks |
| 5 s of speech | 0.06 to 0.11 s |
| 5.4 s of speech, processor alone, 4 threads | about 0.5 s |
| 11 s of speech, Intel Mac: 4 virtual cores of a Core i7 of 2018, processor alone | 2 to 3 s |
| The same, with its graphics card, a virtual one | 13 to 16 s, and 9 to 45 s to load the model |
| Half an hour of recorded speech, given as a file | 23 s |
| 12 s of speech, Windows, 2 cores of a cloud machine, no graphics card | 2.3 s until the text is written |
| From the release of the key to the text, in the app, on a busy machine | 0.20 to 0.25 s |

With a graphics card kept busy by something else, 5 s of speech take 0.24 s, against 1.3 s for Whisper.

The model is in memory only around a dictation: about 700 MB, given back three minutes after the last one. Loading it again
costs less than the system takes to bring back the memory of a program left idle: the version before kept Whisper in memory,
and waited up to 18 s for it after a long pause.

## Cutting long dictations

A dictation is cut at a silence between its 20th and its 29th second, and each piece is transcribed while the next is spoken.
Against the same audio transcribed in one go, 3.3 % of the words differ; cutting from 12 s, 5.1 %; from 8 s, 5.8 %.

## Names

`names::restore` changes a word when the model was unsure of it and it sounds like a name of the dictionary. On 1,536 words of
French sentences without any of these names, and a dictionary of 138, it changes nothing.

## The AI clean-up

Claude Haiku through the Claude Code CLI, five dictations, median from the end of speech:

| | |
|---|---|
| The CLI started when the text is ready | 2.5 s |
| The CLI started while the person speaks, as Plume does | 1.1 s |
