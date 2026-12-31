// transcribe: speech on standard input, its text on standard output.
//
//     record | transcribe
//     transcribe < note.wav
//
// The sound is 16 kHz mono: a WAV file, or 16-bit little-endian samples with no header, which
// is what `record` writes. The speech engine is transcribe.cpp. Nothing is sent anywhere and
// nothing is saved.
//
// Exit codes: 0, also for silence (no text); 1 it failed; 2 the arguments or the sound are
// wrong; 3 the model isn't there.

#include "transcribe.h"

#define DR_WAV_IMPLEMENTATION
#define DR_WAV_NO_STDIO
#include "dr_wav.h"

#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

enum { RATE = 16000, FAILED = 1, WRONG = 2, NO_MODEL = 3 };
// An hour of 16-bit samples.
#define MOST ((size_t) RATE * 2 * 3600)
// Shorter than this is a slip on the shortcut, not a word.
#define SHORTEST (RATE / 10)

static const char USAGE[] =
    "usage: transcribe [-l language] [-m model.gguf] [-t threads] < sound\n"
    "\n"
    "Writes the text of 16 kHz mono speech: a WAV file, or 16-bit samples without a header.\n"
    "  -l  the language's code, such as en or de (default: found from the speech)\n"
    "  -m  the model (default: $XDG_DATA_HOME/nami/dictation/model.gguf)\n"
    "  -t  processor threads (default: the engine's choice)\n";

static void quiet(transcribe_log_level level, const char * msg, void * data) {
    (void) data;
    if (level == TRANSCRIBE_LOG_LEVEL_ERROR) {
        fputs(msg, stderr);
    }
}

static unsigned char * read_all(size_t * size) {
    size_t          room = 1 << 20, n = 0;
    unsigned char * all = malloc(room);
    while (all) {
        ssize_t got = read(STDIN_FILENO, all + n, room - n);
        if (got < 0 && errno == EINTR) {
            continue;
        }
        if (got < 0 || n > MOST) {
            free(all);
            return NULL;
        }
        if (got == 0) {
            *size = n;
            return all;
        }
        n += (size_t) got;
        if (n == room) {
            unsigned char * more = realloc(all, room *= 2);
            if (!more) {
                free(all);
            }
            all = more;
        }
    }
    return NULL;
}

static uint32_t le32(const unsigned char * b) {
    return b[0] | (uint32_t) b[1] << 8 | (uint32_t) b[2] << 16 | (uint32_t) b[3] << 24;
}

// A WAV file written to a pipe says its sound is 4 GB, or 0: the length wasn't known when the
// header was written. The sound is then what follows.
static void true_length(unsigned char * wav, size_t size) {
    for (size_t at = 12; at + 8 <= size;) {
        size_t   rest = size - at - 8;
        uint32_t said = le32(wav + at + 4);
        if (!memcmp(wav + at, "data", 4)) {
            if (said == 0 || said > rest) {
                for (int i = 0; i < 4; i++) {
                    wav[at + 4 + (size_t) i] = (unsigned char) (rest >> 8 * i);
                }
            }
            return;
        }
        if (said > rest) {
            return;
        }
        at += 8 + (size_t) said + (said & 1);
    }
}

// The samples as floats, mono; NULL with a reason written when it isn't sound we take.
static float * samples_of(unsigned char * bytes, size_t size, size_t * count) {
    if (size >= 12 && !memcmp(bytes, "RIFF", 4) && !memcmp(bytes + 8, "WAVE", 4)) {
        unsigned     channels = 0, rate = 0;
        drwav_uint64 frames   = 0;
        true_length(bytes, size);
        float * all = drwav_open_memory_and_read_pcm_frames_f32(bytes, size, &channels, &rate, &frames, NULL);
        if (!all || channels == 0) {
            fputs("transcribe: the WAV file can't be read\n", stderr);
            return NULL;
        }
        if (rate != RATE) {
            fprintf(stderr, "transcribe: the sound is %u Hz, not 16000: ffmpeg -i in.wav -ar 16000 -ac 1 out.wav\n", rate);
            return NULL;
        }
        for (drwav_uint64 i = 0; channels > 1 && i < frames; i++) {
            float sum = 0;
            for (unsigned c = 0; c < channels; c++) {
                sum += all[i * channels + c];
            }
            all[i] = sum / (float) channels;
        }
        *count = (size_t) frames;
        return all;
    }
    size_t  n   = size / 2;
    float * all = malloc((n ? n : 1) * sizeof(float));
    for (size_t i = 0; all && i < n; i++) {
        all[i] = (float) (int16_t) (bytes[2 * i] | bytes[2 * i + 1] << 8) / 32768.0f;
    }
    *count = n;
    return all;
}

static int default_model(char * path, size_t room) {
    const char * data = getenv("XDG_DATA_HOME");
    const char * home = getenv("HOME");
    int          n    = data && *data ? snprintf(path, room, "%s/nami/dictation/model.gguf", data)
                                      : snprintf(path, room, "%s/.local/share/nami/dictation/model.gguf", home ? home : "");
    return n > 0 && (size_t) n < room;
}

int main(int argc, char ** argv) {
    char         kept[4096];
    const char * model    = NULL;
    const char * language = NULL;
    int          threads  = 0;
    for (int o; (o = getopt(argc, argv, "l:m:t:h")) != -1;) {
        switch (o) {
            case 'l': language = optarg; break;
            case 'm': model = optarg; break;
            case 't': threads = atoi(optarg); break;
            case 'h': fputs(USAGE, stdout); return 0;
            default: fputs(USAGE, stderr); return WRONG;
        }
    }
    if (optind != argc || threads < 0 || isatty(STDIN_FILENO)) {
        fputs(USAGE, stderr);
        return WRONG;
    }
    if (!model) {
        if (!default_model(kept, sizeof kept)) {
            return FAILED;
        }
        model = kept;
    }
    // Before the sound: a script hears at once that there's no model.
    if (access(model, R_OK) != 0) {
        fprintf(stderr, "transcribe: no model at %s\n", model);
        return NO_MODEL;
    }

    size_t          size = 0, count = 0;
    unsigned char * bytes = read_all(&size);
    if (!bytes) {
        fputs("transcribe: the sound can't be read, or is longer than an hour\n", stderr);
        return WRONG;
    }
    float * samples = samples_of(bytes, size, &count);
    free(bytes);
    if (!samples) {
        return WRONG;
    }
    if (count < SHORTEST) {
        return 0;
    }

    transcribe_log_set(quiet, NULL);
    transcribe_init_backends_default();
    struct transcribe_session_params session_params;
    transcribe_session_params_init(&session_params);
    session_params.n_threads = threads;
    struct transcribe_run_params run;
    transcribe_run_params_init(&run);
    run.language = language;

    struct transcribe_session * session = NULL;
    transcribe_status           st      = transcribe_open(model, NULL, &session_params, &session);
    if (st == TRANSCRIBE_OK) {
        st = transcribe_run(session, samples, (int) count, &run);
    }
    if (st != TRANSCRIBE_OK) {
        fprintf(stderr, "transcribe: %s\n", transcribe_status_string(st));
        return FAILED;
    }
    const char * text = transcribe_full_text(session);
    while (*text == ' ') {
        text++;
    }
    if (*text) {
        puts(text);
    }
    // The process ends here: the system takes the memory back faster than freeing it would.
    return fflush(stdout) == 0 ? 0 : FAILED;
}
