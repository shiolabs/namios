#!/bin/sh
# dictation-model, with a small file in the model's place. usage: test-model.sh <dictation-model>
set -u
m=$1 bad=0
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
export XDG_DATA_HOME="$d/data"; f=$d/data/nami/dictation/model.gguf
head -c 300000 /dev/urandom > "$d/file"
export DICTATION_MODEL_URL="file://$d/file" DICTATION_MODEL_SIZE=300000
DICTATION_MODEL_SHA256=$(sha256sum < "$d/file" | cut -d ' ' -f 1); export DICTATION_MODEL_SHA256
is() { if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAILED: $1: '$3', not '$2'"; bad=1; fi; }
"$m" path > /dev/null; is "no model yet" 3 $?
"$m" 2> /dev/null; is "a download" 0 $?
cmp -s "$d/file" "$f"; is "it's the file" 0 $?
is "where it is" "$f" "$("$m" path)"
DICTATION_MODEL_URL=file:///nonexistent "$m"; is "nothing is downloaded twice" 0 $?
"$m" remove; "$m" path; is "removed" 3 $?
head -c 100000 "$d/file" > "$f.part"
"$m" 2> /dev/null; cmp -s "$d/file" "$f"; is "a stopped download goes on" 0 $?
"$m" remove; cp "$d/file" "$f.part"
DICTATION_MODEL_URL=file:///nonexistent "$m" 2> /dev/null; is "one that was whole is used" 0 $?
"$m" remove
DICTATION_MODEL_SHA256=0 "$m" 2> /dev/null; is "a wrong checksum" 1 $?
is "and nothing of it stays" "" "$(find "$d/data" -name 'model*')"
DICTATION_MODEL_URL=file:///nonexistent "$m" 2> /dev/null; is "no such file" 1 $?
( flock 9; "$m" 2> /dev/null; is "one at a time" 1 $?; exit $bad ) 9> "$d/data/nami/dictation/lock" || bad=1
"$m" nonsense 2> /dev/null; is "a wrong argument" 2 $?
DICTATION_MODEL_SIZE=999999999999999 "$m" 2> "$d/said"; is "too large for the disk" 1 $?
is "and says so" "There isn't enough free space for the speech model." "$(cat "$d/said")"

# The service, with a pipe as systemd's, a network that is slow, and what a component asks and watches.
m=$(realpath "$m"); export XDG_RUNTIME_DIR="$d/run"; r=$d/run/nami-dictation-model; mkdir -p "$r" "$d/bin"; mkfifo "$r/ask"
printf '#!/bin/sh\nshift 5; echo "$1" >> "%s/notes"\n' "$d" > "$d/bin/notify-send"
cat > "$d/bin/curl" <<'X'
#!/bin/sh
while [ $# -gt 1 ]; do [ "$1" != -o ] || out=$2; shift; done
[ -z "${OFFLINE:-}" ] || exit 6
f=${1#file://}
while n=$(stat -c %s "$out" 2> /dev/null || echo 0); [ "$n" -lt 300000 ]; do tail -c +$((n + 1)) "$f" | head -c 30000 >> "$out"; sleep .1; done
X
chmod +x "$d/bin/"*; PATH="$d/bin:$PATH"
exec 8<> "$r/ask"
serve() { "$m" ask "$1"; "$m" serve 3<&8 8<&- 2> /dev/null & s=$!; }
last() { tail -n 1 "$r/state"; }
until_says() { for _ in $(seq 100); do case $(last) in *"$1"*) echo yes; return ;; esac; sleep .05; done; last; }
serve state; wait $s; is "the service: its state, and it ends" '{"there": false, "downloading": false, "done": 0, "size": 300000, "failed": ""}' "$(last)"
"$m" watch > "$d/watched" & w=$!
serve download; is "it downloads" yes "$(until_says '"downloading": true')"; sleep .5
"$m" ask stop; wait $s; is "stopped" yes "$(until_says '"downloading": false')"
is "its part is kept" yes "$([ -s "$f.part" ] && [ "$(stat -c %s "$f.part")" -lt 300000 ] && echo yes)"
is "and nothing goes on" "" "$(pgrep -f "$d/bin/curl")"
serve download; wait $s; cmp -s "$d/file" "$f"; is "downloaded" 0 $?
is "it says so" "Dictation Is Ready" "$(cat "$d/notes")"
serve remove; wait $s; is "removed" "no yes" "$([ -e "$f" ] && echo yes || echo no) $(until_says '"there": false')"
OFFLINE=1; export OFFLINE; serve download; wait $s; is "no network" yes "$(until_says 'Check the connection')"; unset OFFLINE
sleep .3; kill $w
is "watch had each of them" "false true false true false" "$(grep -o '"downloading": [a-z]*' "$d/watched" | cut -d ' ' -f 2 | uniq | head -5 | xargs)"
r2=$d/later; mkdir -p "$r2/nami-dictation-model"
XDG_RUNTIME_DIR=$r2 "$m" watch > "$d/watched2" & w=$!; sleep .3; is "watch says that the service isn't running" 1 "$(grep -c "isn't running" "$d/watched2")"
kill $w; "$m" ask nonsense 2> /dev/null; is "asked for something else" 2 $?
exit $bad
