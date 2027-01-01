#!/bin/sh
# dictate, with stand-ins for the microphone, the speech engine, the text field and the
# notifications. usage: test-dictate.sh <dictate>
set -u
bad=0; d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
export XDG_RUNTIME_DIR="$d/run" T="$d"; mkdir -p "$d/run" "$d/bin"; cp "$1" "$d/bin/dictate"
put() { { echo '#!/bin/sh'; cat; } > "$d/bin/$1"; chmod +x "$d/bin/$1"; }
put record <<'X'
trap 'echo sound; exit 0' TERM
while :; do sleep .05; done
X
put transcribe <<'X'
said=$(cat); [ -n "$said" ] || exit 0
sleep "${SLOW:-0.3}"; [ -z "${BROKEN:-}" ] || exit 1; echo "the words"
X
put type-text <<'X'
t=$(cat); [ -n "$t" ] || exit 0
[ -z "${CHANGED:-}" ] || { echo "$t"; exit 4; }
echo "$t" >> "$T/field"
X
put dictation-model <<'X'
[ "$1" = path ] || { echo "$*" >> "$T/asked"; exit 0; }
[ -z "${MISSING:-}" ] || exit 3
X
put notify-send <<'X'
echo "$*" >> "$T/said"; echo "${ANSWER:-}"
X
put wl-copy <<'X'
cat > "$T/copied"
X
put nami-desktop < /dev/null
# The keyboard: the file held is the shortcut held down, and the file esc is Esc pressed.
put niri <<'X'
[ -z "${NO_NIRI:-}" ] || { echo "error: unrecognized subcommand" >&2; exit 2; }
echo $$ >> "$T/niris"
case $2 in
  bound-keys-released) while [ -e "$T/held" ]; do sleep .02; done ;;
  take-key) [ "$3" = Escape ] || exit 1; while [ ! -e "$T/esc" ]; do sleep .02; done; rm "$T/esc" ;;
esac
X
PATH="$d/bin:$PATH"
is() { if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAILED: $1: '$3', not '$2'"; bad=1; fi; }
field() { cat "$d/field" 2>/dev/null; rm -f "$d/field"; }
until_state() { for _ in $(seq 100); do [ "$(dictate state)" = "$1" ] && return; sleep .05; done; }
is "off at first" off "$(dictate state)"
dictate & p=$!; until_state listening; is "listening" listening "$(dictate state)"
dictate; is "the second press stops" transcribing "$(dictate state)"
wait $p; is "it ends well" 0 $?; is "and types" "the words" "$(field)"; is "off after" off "$(dictate state)"
is "nothing is left" lock "$(ls "$d/run/nami-dictation")"
dictate & p=$!; until_state listening; sleep .2; dictate cancel; wait $p; is "cancelled while listening" "" "$(field)"; is "and off" off "$(dictate state)"
SLOW=3 dictate & p=$!; until_state listening; sleep .2; dictate stop; sleep .3; dictate cancel; wait $p; is "cancelled while transcribing" "" "$(field)"
CHANGED=1 ANSWER=copy dictate & p=$!; until_state listening; sleep .2; dictate; wait $p; is "the field changed: Copy" "the words" "$(cat "$d/copied")"; is "and nothing typed" "" "$(field)"
rm -f "$d/copied" "$d/said"; CHANGED=1 ANSWER=discard dictate & p=$!; until_state listening; sleep .2; dictate; wait $p; is "Discard" no "$([ -e "$d/copied" ] && echo yes || echo no)"
rm -f "$d/said"; BROKEN=1 dictate & p=$!; until_state listening; sleep .2; dictate; wait $p; is "transcribe fails" 1 $?; is "and says so" 1 "$(grep -c 'Dictation Failed' "$d/said")"
MISSING=1 dictate 2> /dev/null; is "no model" 3 $?
sleep .3; is "and nothing is downloaded unasked" no "$([ -e "$d/asked" ] && echo yes || echo no)"
MISSING=1 ANSWER=download dictate 2> /dev/null; sleep .5; is "Download in the notification" "ask download" "$(cat "$d/asked")"
dictate & p=$!; until_state listening; sleep .2; kill -9 $p; pkill -9 -P $p; kill -9 "$(cat "$d/run/nami-dictation/record")"; sleep .3; is "killed: its state isn't believed" off "$(dictate state)"
dictate & p=$!; until_state listening; sleep .2; dictate; wait $p; is "and the next one works" "the words" "$(field)"
dictate stop; is "stop when it's off" 0 $?
left() { sleep .3; for p in $(cat "$d/niris"); do kill -0 "$p" 2> /dev/null && echo "$p"; done; rm -f "$d/niris"; }
is "no key is waited for after it ended" "" "$(left)"
touch "$d/held"; dictate & p=$!; until_state listening; sleep .8; is "held: it listens" listening "$(dictate state)"; rm "$d/held"; wait $p; is "let go: it types" "the words" "$(field)"
touch "$d/held"; dictate & p=$!; until_state listening; sleep .1; rm "$d/held"; sleep .8; is "a tap: it goes on listening" listening "$(dictate state)"; dictate; wait $p; is "until the next" "the words" "$(field)"
dictate & p=$!; until_state listening; sleep .2; touch "$d/esc"; wait $p; is "Esc while listening: ends well" 0 $?; is "and types nothing" "" "$(field)"; is "and is off" off "$(dictate state)"
SLOW=3 dictate & p=$!; until_state listening; sleep .2; dictate; sleep .3; touch "$d/esc"; wait $p; is "Esc while transcribing" "" "$(field)"
touch "$d/held"; dictate & p=$!; until_state listening; sleep .6; touch "$d/esc"; wait $p; rm "$d/held"; is "Esc while held" "" "$(field)"
NO_NIRI=1 dictate & p=$!; until_state listening; sleep .8; is "another niri: it listens" listening "$(dictate state)"; dictate; wait $p; is "and types" "the words" "$(field)"
touch "$d/held"; dictate & p=$!; until_state listening; sleep .6; kill -9 $p; pkill -9 -P $p -f record; is "killed: Esc is given back" "" "$(left)"; rm -f "$d/held"; kill -9 "$(cat "$d/run/nami-dictation/record")" 2> /dev/null
dictate nonsense 2> /dev/null; is "a wrong argument" 2 $?
exit $bad
