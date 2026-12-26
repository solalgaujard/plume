// The door between Rust and whisper.cpp. Its headers stop here, and so do C++ exceptions: every entry point
// answers with a null pointer or a code that is not zero.

#include "parakeet.h"
#include "whisper.h"

#include <string>

typedef void (*plume_piece)(void * words, const char * text, float confidence);

struct plume_speech {
    parakeet_context * parakeet = nullptr;
    whisper_context * whisper = nullptr;
    std::string detector;

    ~plume_speech() {
        parakeet_free(parakeet);
        whisper_free(whisper);
    }
};

static int run_parakeet(parakeet_context * model, const float * samples, int count, int threads, plume_piece piece, void * words) {
    parakeet_full_params params = parakeet_full_default_params(PARAKEET_SAMPLING_GREEDY);
    params.n_threads = threads;
    params.no_context = true;
    if (int failure = parakeet_full(model, params, samples, count)) {
        return failure;
    }
    for (int s = 0; s < parakeet_full_n_segments(model); s++) {
        for (int t = 0; t < parakeet_full_n_tokens(model, s); t++) {
            piece(words, parakeet_full_get_token_text(model, s, t), parakeet_full_get_token_data(model, s, t).p);
        }
    }
    return 0;
}

static int run_whisper(const plume_speech & speech, const float * samples, int count, int threads, const char * language,
                       const char * prompt, plume_piece piece, void * words) {
    whisper_full_params params = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    params.n_threads = threads;
    params.greedy.best_of = 2;
    params.no_context = true;
    params.no_timestamps = true;
    params.suppress_nst = true;
    params.print_progress = false;
    params.language = language;
    params.initial_prompt = prompt;
    // Whisper invents sentences on silence. It only hears what the voice detector keeps: pauses of half a second
    // or more are taken out, with a margin wide enough for words said under one's breath.
    params.vad = true;
    params.vad_model_path = speech.detector.c_str();
    params.vad_params.min_silence_duration_ms = 500;
    params.vad_params.speech_pad_ms = 200;
    if (int failure = whisper_full(speech.whisper, params, samples, count)) {
        return failure;
    }
    for (int s = 0; s < whisper_full_n_segments(speech.whisper); s++) {
        piece(words, whisper_full_get_segment_text(speech.whisper, s), 1.0f);
    }
    return 0;
}

extern "C" {

// `detector`: the voice detector a Whisper model needs. Null for a Parakeet model.
plume_speech * plume_speech_load(const char * model, const char * detector, bool gpu) {
    plume_speech * speech = nullptr;
    try {
        speech = new plume_speech;
        if (detector) {
            whisper_context_params params = whisper_context_default_params();
            params.use_gpu = gpu;
            speech->detector = detector;
            speech->whisper = whisper_init_from_file_with_params(model, params);
        } else {
            parakeet_context_params params = parakeet_context_default_params();
            params.use_gpu = gpu;
            speech->parakeet = parakeet_init_from_file_with_params(model, params);
        }
        if (speech->parakeet || speech->whisper) {
            return speech;
        }
    } catch (...) {
    }
    delete speech;
    return nullptr;
}

int plume_speech_run(plume_speech * speech, const float * samples, int count, int threads, const char * language,
                     const char * prompt, plume_piece piece, void * words) {
    try {
        return speech->parakeet ? run_parakeet(speech->parakeet, samples, count, threads, piece, words)
                                : run_whisper(*speech, samples, count, threads, language, prompt, piece, words);
    } catch (...) {
        return -100;
    }
}

void plume_speech_free(plume_speech * speech) {
    delete speech;
}

void plume_speech_log(ggml_log_callback sink) {
    whisper_log_set(sink, nullptr);
    parakeet_log_set(sink, nullptr);
}

}
