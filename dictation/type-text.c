// type-text: puts the text on standard input in the text field that has the cursor.
//
//     record | transcribe | type-text
//     echo "Can we move the meeting to Thursday?" | type-text
//     type-text --space     a space first, when the cursor is right after a word or its punctuation
//
// It watches the field from its start to the end of its input, and types only if that's still
// the field, with the cursor where it was. A password field gets nothing. Text that can't be
// typed is printed on standard output instead, with the reason on standard error. It types
// characters only: line breaks and tabs become spaces, so it never presses Enter.
//
// The field is Wayland's input-method-unstable-v2, which apps' text fields support for typing
// Chinese and Japanese. The clipboard isn't used.
//
// Exit codes: 0 typed, also for no text; 1 there's no compositor, or it has no input methods or
// another one is running; 2 the arguments or the text are wrong; 3 no field to type in; 4 the
// field changed; 5 a password field.

#include "input-method-unstable-v2-client-protocol.h"

#include <errno.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <wayland-client.h>

enum { TYPED = 0, FAILED = 1, WRONG = 2, NO_FIELD = 3, CHANGED = 4, PASSWORD = 5 };
// More than an hour of speech.
#define MOST ((size_t) 1 << 20)
// A Wayland message is 4096 bytes at most, with its header.
#define PIECE 4000

// zwp_text_input_v3's content purposes and hints, which the field says.
enum { PURPOSE_PASSWORD = 8, PURPOSE_PIN = 9, HINT_HIDDEN = 0x40, HINT_SENSITIVE = 0x80 };

struct field {
    bool active;
    // What's around the cursor, when the app says.
    char *text;
    uint32_t cursor, anchor;
    uint32_t hint, purpose;
};

static struct wl_seat *seat;
static struct zwp_input_method_manager_v2 *manager;
// What's said since the last `done`, and what was so then.
static struct field next, now;
static uint32_t serial;
static bool unavailable;
// The field at the start; whether it was left, or changed, since.
static bool started, left;
static struct field first;

static bool same(const char *a, const char *b) { return a == b || (a && b && strcmp(a, b) == 0); }

static char *copy(const char *s) {
    char *c = s ? strdup(s) : NULL;
    if (s && !c) { perror("type-text"); exit(FAILED); }
    return c;
}

static void on_activate(void *d, struct zwp_input_method_v2 *im) {
    (void) d; (void) im;
    // (A field that's activated again is another, or this one after it was left.)
    if (started && first.active) left = true;
    free(next.text);
    next = (struct field) { .active = true };
}
static void on_deactivate(void *d, struct zwp_input_method_v2 *im) {
    (void) d; (void) im;
    next.active = false;
    if (started) left = true;
}
static void on_surrounding(void *d, struct zwp_input_method_v2 *im, const char *text, uint32_t cursor, uint32_t anchor) {
    (void) d; (void) im;
    free(next.text);
    next.text = copy(text);
    next.cursor = cursor;
    next.anchor = anchor;
}
static void on_cause(void *d, struct zwp_input_method_v2 *im, uint32_t cause) { (void) d; (void) im; (void) cause; }
static void on_content(void *d, struct zwp_input_method_v2 *im, uint32_t hint, uint32_t purpose) {
    (void) d; (void) im;
    next.hint = hint;
    next.purpose = purpose;
}
static void on_done(void *d, struct zwp_input_method_v2 *im) {
    (void) d; (void) im;
    serial++;
    free(now.text);
    now = next;
    now.text = copy(next.text);
}
static void on_unavailable(void *d, struct zwp_input_method_v2 *im) { (void) d; (void) im; unavailable = true; }

static const struct zwp_input_method_v2_listener field_events = {
    .activate = on_activate, .deactivate = on_deactivate, .surrounding_text = on_surrounding, .text_change_cause = on_cause,
    .content_type = on_content, .done = on_done, .unavailable = on_unavailable,
};

static void on_global(void *d, struct wl_registry *r, uint32_t name, const char *interface, uint32_t version) {
    (void) d; (void) version;
    if (!strcmp(interface, wl_seat_interface.name) && !seat) seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
    if (!strcmp(interface, zwp_input_method_manager_v2_interface.name)) manager = wl_registry_bind(r, name, &zwp_input_method_manager_v2_interface, 1);
}
static void on_global_gone(void *d, struct wl_registry *r, uint32_t name) { (void) d; (void) r; (void) name; }
static const struct wl_registry_listener registry_events = { .global = on_global, .global_remove = on_global_gone };

static char *text;
static size_t length;

// One read of standard input; false at its end.
static bool read_more(void) {
    static size_t room;
    if (length + 4096 + 1 > room) {
        room = room ? room * 2 : 8192;
        text = realloc(text, room);
        if (!text) { perror("type-text"); exit(FAILED); }
    }
    ssize_t n = read(STDIN_FILENO, text + length, 4096);
    if (n < 0 && errno == EINTR) return true;
    if (n < 0) { perror("type-text: standard input"); exit(FAILED); }
    length += (size_t) n;
    if (length > MOST) { fprintf(stderr, "type-text: more than 1 MB of text\n"); exit(WRONG); }
    return n > 0;
}

static void read_rest(void) { while (read_more()) {} }

// The length of the UTF-8 character at `s`, or 0 when it isn't one.
static size_t character(const unsigned char *s, size_t rest) {
    size_t n = s[0] < 0x80 ? 1 : s[0] >= 0xc2 && s[0] < 0xe0 ? 2 : (s[0] & 0xf0) == 0xe0 ? 3 : s[0] >= 0xf0 && s[0] < 0xf5 ? 4 : 0;
    if (!n || n > rest) return 0;
    for (size_t i = 1; i < n; i++) if ((s[i] & 0xc0) != 0x80) return 0;
    if ((s[0] == 0xe0 && s[1] < 0xa0) || (s[0] == 0xed && s[1] > 0x9f) || (s[0] == 0xf0 && s[1] < 0x90) || (s[0] == 0xf4 && s[1] > 0x8f)) return 0;
    return n;
}

// Control characters become spaces, and those at the end go; what isn't UTF-8 is refused.
static void clean(void) {
    if (!text) text = calloc(1, 1);
    if (!text) { perror("type-text"); exit(FAILED); }
    size_t to = 0;
    for (size_t i = 0; i < length;) {
        const unsigned char *s = (const unsigned char *) text + i;
        size_t n = character(s, length - i);
        if (!n) { fprintf(stderr, "type-text: the text isn't UTF-8\n"); exit(WRONG); }
        bool control = s[0] < 0x20 || s[0] == 0x7f || (s[0] == 0xc2 && s[1] < 0xa0);
        if (control) text[to++] = ' ';
        else { memmove(text + to, s, n); to += n; }
        i += n;
    }
    while (to > 0 && text[to - 1] == ' ') to--;
    text[length = to] = 0;
}

// Whether what's before the cursor (or the selection the text replaces) is a word or what ends
// one: not a space, and nothing that opens something. Unknown when the app doesn't say.
static bool after_word(const struct field *f) {
    size_t at = f->cursor < f->anchor ? f->cursor : f->anchor;
    if (!f->text || !at || at > strlen(f->text)) return false;
    const unsigned char *s = (const unsigned char *) f->text + at;
    if (s[-1] < 0x80) return s[-1] > ' ' && s[-1] != 0x7f && !strchr("([{<\"'`/\\@#$_-~=", s[-1]);
    // Non-breaking space and «; “ ‘ „ ‚; the narrow and other spaces of U+2000.
    if (at >= 2 && s[-2] == 0xc2 && (s[-1] == 0xa0 || s[-1] == 0xab)) return false;
    if (at >= 3 && s[-3] == 0xe2 && s[-2] == 0x80 && (s[-1] <= 0x8a || s[-1] == 0xaf || s[-1] == 0x98 || s[-1] == 0x9a || s[-1] == 0x9c || s[-1] == 0x9e)) return false;
    return true;
}

// Not typed: the text, for whoever asked, and why.
static int refuse(int code, const char *why) {
    if (length) {
        fprintf(stderr, "type-text: %s\n", why);
        if (puts(text) == EOF || fflush(stdout) == EOF) return FAILED;
    }
    return length ? code : TYPED;
}

int main(int argc, char **argv) {
    bool space = argc == 2 && !strcmp(argv[1], "--space");
    if (argc > 1 && !space) {
        bool help = !strcmp(argv[1], "--help") || !strcmp(argv[1], "-h");
        fprintf(help ? stdout : stderr, "usage: type-text [--space] < text\nTypes the text in the field that has the cursor. Prints it if it can't.\n--space: a space first, when the cursor is right after a word.\n");
        return help ? 0 : WRONG;
    }
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) { read_rest(); clean(); return refuse(FAILED, "no Wayland compositor"); }
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &registry_events, NULL);
    wl_display_roundtrip(display);
    if (!manager || !seat) { read_rest(); clean(); return refuse(FAILED, "the compositor has no input methods"); }
    struct zwp_input_method_v2 *im = zwp_input_method_manager_v2_get_input_method(manager, seat);
    zwp_input_method_v2_add_listener(im, &field_events, NULL);
    // The compositor tells the app there's an input method, and the app answers with its field.
    struct pollfd wait[2] = { { .fd = wl_display_get_fd(display), .events = POLLIN }, { .fd = STDIN_FILENO, .events = POLLIN } };
    int patience = 1500;
    bool more = true;
    while (more || (!now.active && !started && !unavailable && patience > 0)) {
        while (wl_display_prepare_read(display) != 0) wl_display_dispatch_pending(display);
        wl_display_flush(display);
        if (now.active && !started && !left) { started = true; first = now; first.text = copy(now.text); }
        wait[1].fd = more ? STDIN_FILENO : -1;
        int n = poll(wait, 2, more && (started || patience <= 0) ? -1 : 50);
        if (n == 0) patience -= 50;
        // (No field in 1.5 s, which a busy app can need: one that has the cursor later isn't where this began.)
        if (patience <= 0) started = true;
        if (n > 0 && wait[0].revents) wl_display_read_events(display); else wl_display_cancel_read(display);
        if (wl_display_dispatch_pending(display) < 0) { while (more) more = read_more(); clean(); return refuse(FAILED, "the compositor closed the connection"); }
        if (more && n > 0 && wait[1].revents) more = read_more();
    }
    wl_display_roundtrip(display);
    clean();
    if (!length) return TYPED;
    if (unavailable) return refuse(FAILED, "another input method is running");
    if (!started && now.active) { started = true; first = now; first.text = copy(now.text); }
    if (!first.active) return refuse(NO_FIELD, "no text field has the cursor");
    if (left || !now.active || !same(first.text, now.text) || first.cursor != now.cursor || first.anchor != now.anchor) return refuse(CHANGED, "the text field changed");
    if (now.purpose == PURPOSE_PASSWORD || now.purpose == PURPOSE_PIN || now.hint & (HINT_HIDDEN | HINT_SENSITIVE)) return refuse(PASSWORD, "it's a password field");
    if (space && text[0] != ' ' && after_word(&now)) {
        char *with = malloc(length + 2);
        if (!with) return refuse(FAILED, "no memory");
        with[0] = ' ';
        memcpy(with + 1, text, length + 1);
        free(text);
        text = with;
        length++;
    }
    for (size_t at = 0; at < length;) {
        size_t end = at + PIECE < length ? at + PIECE : length;
        while (end < length && ((unsigned char) text[end] & 0xc0) == 0x80) end--;
        char kept = text[end];
        text[end] = 0;
        zwp_input_method_v2_commit_string(im, text + at);
        text[end] = kept;
        zwp_input_method_v2_commit(im, serial);
        if (wl_display_roundtrip(display) < 0) return refuse(FAILED, "the compositor closed the connection");
        at = end;
    }
    zwp_input_method_v2_destroy(im);
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    return TYPED;
}
