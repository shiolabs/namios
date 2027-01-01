#!/bin/sh
# The shortcut held, tapped and Esc: dictate started by namiOS's niri, in a compositor without a
# screen, typing in GNOME Text Editor's field. The microphone is a sound file, at its speed.
# usage: test-keys.sh <bin folder with transcribe and type-text> <niri> <model.gguf> <jfk.wav>,
# with sway, python3, gnome-text-editor and util-linux on the PATH.
set -u
bins=$1 niri=$2 model=$3 bad=0
d=$(mktemp -d); all=
trap 'kill $all 2>/dev/null; sleep .3; rm -rf "$d"' EXIT
unset DBUS_SESSION_BUS_ADDRESS GTK_IM_MODULE WAYLAND_DISPLAY DISPLAY SWAYSOCK NIRI_SOCKET
export T="$d" HOME="$d/home" XDG_RUNTIME_DIR="$d/run" XDG_CONFIG_HOME="$d/home/c" XDG_CACHE_HOME="$d/home/k" XDG_DATA_HOME="$d/home/d" XDG_STATE_HOME="$d/home/s"
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=gles2 GSETTINGS_BACKEND=memory GTK_A11Y=none GSK_RENDERER=cairo
mkdir -p "$HOME" "$d/bin" "$d/run"; chmod 700 "$d/run"
tail -c +79 "$4" > "$d/raw"; MODEL=$model; export MODEL
put() { { echo '#!/bin/sh'; cat; } > "$d/bin/$1"; chmod +x "$d/bin/$1"; }
put record <<'X'
trap 'exit 0' TERM
i=0; while [ $i -lt 110 ]; do dd if="$T/raw" bs=3200 skip=$i count=1 2> /dev/null; i=$((i + 1)); sleep .1; done
X
put dictation-model <<'X'
echo "$MODEL"
X
put notify-send <<'X'
echo "$*" >> "$T/said"
X
put nami-desktop < /dev/null
put transcribe <<X
exec "$bins/transcribe" -m "\$MODEL" "\$@" 2>> "$d/transcribe.log"
X
# (Kept beside the field's: GNOME Text Editor doesn't save with a keyboard as bare as this one.)
put type-text <<X
t=\$(cat); [ -n "\$t" ] || exit 0
printf '%s\n' "\$t" | "$bins/type-text" "\$@" && printf '%s ' "\$t" >> "$d/note.typed"
X
cp "$(dirname "$0")/dictate" "$d/bin/"; ln -s "$niri" "$d/bin/niri"
PATH="$d/bin:$PATH"
sockets() { ls "$XDG_RUNTIME_DIR" | grep -x 'wayland-[0-9]*'; }
wait_for() { for _ in $(seq 900); do [ -z "$(eval "$1")" ] || return 0; sleep .1; done; echo "FAILED: nothing from: $1"; tail "$d"/*.log; exit 1; }
echo 'output HEADLESS-1 resolution 1000x700' > "$d/sway"
sway -c "$d/sway" > "$d/sway.log" 2>&1 & all=$!
wait_for sockets; outer=$(sockets | head -n 1)
cat > "$d/niri.kdl" <<'X'
hotkey-overlay { skip-at-startup; }
binds { Mod+Shift+D repeat=false { spawn "dictate"; }; }
X
# (Nested, niri's Mod is Alt.)
WAYLAND_DISPLAY=$outer niri -c "$d/niri.kdl" > "$d/niri.log" 2>&1 & all="$all $!"
wait_for "sockets | grep -vx $outer"; inner=$(sockets | grep -vx "$outer" | head -n 1)
NIRI_SOCKET=$(ls "$XDG_RUNTIME_DIR"/niri*.sock | head -n 1); export NIRI_SOCKET
mkfifo "$d/keys"; WAYLAND_DISPLAY=$outer python3 "$(dirname "$0")/test-keyboard.py" < "$d/keys" & all="$all $!"
exec 8> "$d/keys"
# By their codes: 1 Esc, 30 A, 32 D, 42 Shift, 56 Alt.
keys() { echo "$*" >&8; }
: > "$d/note"; WAYLAND_DISPLAY=$inner gnome-text-editor --standalone "$d/note" > "$d/editor.log" 2>&1 & all="$all $!"
wait_for 'niri msg focused-window 2> /dev/null | grep "App ID"'; sleep 2
ms() { echo $(($(date +%s%N) / 1000000)); }
state() { dictate state; }
until_state() { for _ in $(seq 200); do [ "$(state)" = "$1" ] && return; sleep .05; done; }
note() { sleep .3; cat "$d/note.typed" 2> /dev/null; }
is() { if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAILED: $1: '$3', not '$2'"; bad=1; fi; }
has() { case $3 in *"$2"*) echo "ok: $1: '$3'" ;; *) echo "FAILED: $1: '$3' has no '$2'"; bad=1 ;; esac; }
# The shortcut, held for so many seconds.
held() { keys +56 +42 +32; sleep "$1"; keys -32 -42 -56; }

held 4 & k=$!; until_state listening; sleep 2; is "held: it listens" listening "$(state)"
wait $k; a=$(ms); until_state off; echo "    off $(($(ms) - a)) ms after the key is let go"
sleep .3; first=$(note); has "let go: it types" "my fellow Americans" "$first"
held .1; until_state listening; sleep 1.5; is "tapped: it listens" listening "$(state)"
a=$(ms); keys +1 -1; until_state off; echo "    off $(($(ms) - a)) ms after Esc"
is "Esc: nothing is typed" "$first" "$(note)"
held .1; until_state listening; sleep 4; held .1; until_state off; sleep .3; has "a tap, and another: it types" "${first}And so" "$(note)"
before=$(note); keys +56 +42 +32; sleep 1.5; keys +1 -1; sleep .5; keys -32 -42 -56; sleep .5
is "Esc while it's held: off" off "$(state)"; is "and nothing is typed" "$before" "$(note)"
timeout 1 niri msg take-key Escape; sleep .3; (niri msg take-key Escape; echo "$?" > "$d/taken") & sleep .5; keys +30 -30; sleep .3; is "another key isn't taken" "" "$(cat "$d/taken" 2> /dev/null)"
keys +1 -1; sleep .5; is "Esc is taken" 0 "$(cat "$d/taken")"
niri msg take-key Nokey 2> /dev/null; is "a key with no such name" 1 $?
a=$(ms); niri msg bound-keys-released; echo "    with no key held, niri answers in $(($(ms) - a)) ms"
is "no notification" "" "$(cat "$d/said" 2> /dev/null)"
is "no program is left" "" "$(pgrep -f "$d/bin/(dictate|record|niri msg)")"
[ $bad = 0 ] || cat "$d/transcribe.log" "$d/editor.log"
exit $bad
