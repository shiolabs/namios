#!/bin/sh
# transcribe on good and bad sound. usage: test.sh <bin/transcribe> <model.gguf> <jfk.wav>
# (jfk.wav: samples/ in transcribe.cpp, 11 s of 16 kHz mono with a 78-byte header.)
set -u
t=$1 model=$2 wav=$3 bad=0
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
said='And so, my fellow Americans, ask not what your country can do for you, ask what you can do for your country.'
# <what> <exit code> <text> <sound> [arguments]
is() {
  what=$1 code=$2 text=$3 sound=$4; shift 4
  got=$("$t" -m "$model" "$@" < "$sound" 2> "$d/err"); r=$?
  if [ $r = "$code" ] && [ "$got" = "$text" ]; then echo "ok: $what"; else echo "FAILED: $what: $r '$got' $(cat "$d/err")"; bad=1; fi
}
tail -c +79 "$wav" > "$d/raw"
{ head -c 74 "$wav"; printf '\377\377\377\377'; cat "$d/raw"; } > "$d/piped.wav"
head -c 96000 /dev/zero > "$d/silence"
head -c 1000 "$d/raw" > "$d/slip"
printf 'RIFF0000WAVEjunk' > "$d/junk"
{ head -c 24 "$wav"; printf '\200\273\0\0'; tail -c +29 "$wav"; } > "$d/48k.wav"
is "a WAV file" 0 "$said" "$wav"
is "samples without a header" 0 "$said" "$d/raw"
is "a WAV file from a pipe" 0 "$said" "$d/piped.wav"
is "a language" 0 "$said" "$d/raw" -l en
is "silence" 0 "" "$d/silence"
is "nothing" 0 "" /dev/null
is "too short for a word" 0 "" "$d/slip"
is "a broken WAV file" 2 "" "$d/junk"
is "48 kHz" 2 "" "$d/48k.wav"
is "a language it doesn't have" 1 "" "$d/raw" -l xx
is "no model" 3 "" "$d/raw" -m /nonexistent
is "a model that isn't one" 1 "" "$d/raw" -m "$d/raw"
exit $bad
