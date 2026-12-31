#!/bin/sh
# type-text, in a compositor without a screen (sway), typing in GNOME Text Editor.
# usage: test-type-text.sh <bin/type-text>, with sway, wtype and gnome-text-editor on the PATH.
set -u
t=$1 bad=0
d=$(mktemp -d); all=
trap 'kill $all 2>/dev/null; rm -rf "$d"' EXIT
unset GTK_IM_MODULE WAYLAND_DISPLAY DISPLAY SWAYSOCK NIRI_SOCKET
export HOME="$d/home" XDG_CONFIG_HOME="$d/home/c" XDG_CACHE_HOME="$d/home/k" XDG_DATA_HOME="$d/home/d" XDG_STATE_HOME="$d/home/s"
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman GSETTINGS_BACKEND=memory GTK_A11Y=none GSK_RENDERER=cairo
mkdir -p "$HOME"
# <what> <exit code> <standard output> <the exit code it had>, its output in $d/out
is() {
  if [ "$4" = "$2" ] && [ "$(cat "$d/out")" = "$3" ]; then echo "ok: $1"; else echo "FAILED: $1: $4 '$(cut -c1-200 "$d/out")' $(cat "$d/err")"; bad=1; fi
}
run() { timeout 10 "$t" "$@" > "$d/out" 2> "$d/err"; }
echo x | run; is "no compositor: the text is printed" 1 x $?
echo "exec sh -c 'echo \$WAYLAND_DISPLAY > $d/display'" > "$d/sway"
sway -c "$d/sway" > "$d/sway.log" 2>&1 & all=$!
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do [ -s "$d/display" ] && break; sleep .5; done
WAYLAND_DISPLAY=$(cat "$d/display"); export WAYLAND_DISPLAY
# (A keyboard that stays: without one no window has the focus.)
wtype -s 200000 & all="$all $!"
sleep .5
echo "hello there" | run; is "no field: the text is printed" 3 "hello there" $?
printf '' | run; is "no text" 0 "" $?
printf '\377\n' | run; is "not UTF-8" 2 "" $?
printf 'Dear Ada:' > "$d/note"
gnome-text-editor --standalone "$d/note" > /dev/null 2>&1 & editor=$!; all="$all $editor"
sleep 5; wtype -k End; sleep .5
printf ' can we move it?\n' | run; is "a field" 0 "" $?
printf ' Blåbær — 日本.\nSecond\tline\n\n' | run; is "line breaks and tabs are spaces" 0 "" $?
sleep .3; echo "three" | run --space; is "--space after a word" 0 "" $?
sleep .3; echo " (" | run; echo "four)" | run --space; is "--space after a bracket" 0 "" $?
sleep .3; echo " “" | run; echo "five.”" | run --space; is "--space after a quote" 0 "" $?
sleep .3; wtype " "; sleep .3; echo "six" | run --space; is "--space after a space" 0 "" $?
long=$(awk 'BEGIN { for (i = 0; i < 3000; i++) printf " ordé" }')
echo "$long" | run; is "longer than a Wayland message" 0 "" $?
{ sleep 2; echo "too late"; } | run & p=$!; sleep 1; wtype x; wait $p; is "the field changed: the text is printed" 4 "too late" $?
{ sleep 2; echo " one"; } | run & p=$!; sleep 1
echo two | timeout 10 "$t" > "$d/out2" 2> "$d/err2"; r=$?
wait $p; is "the first of two" 0 "" $?
mv "$d/out2" "$d/out"; mv "$d/err2" "$d/err"; is "the second" 1 two $r
# (Again until it's saved: a busy editor loses a key now and then.)
sleep .5; for _ in 1 2 3 4 5 6 7 8 9 10; do wtype -M ctrl s -m ctrl; sleep .5; [ "$(wc -c < "$d/note")" -gt 20 ] && break; done
printf 'Dear Ada: can we move it? Blåbær — 日本. Second line three (four) “five.” six%sx one' "$long" > "$d/wanted"
cp "$d/note" "$d/out"; is "what the file has" 0 "$(cat "$d/wanted")" 0
kill $editor; sleep 1
echo nowhere | run; is "the field is gone" 3 nowhere $?
exit $bad
